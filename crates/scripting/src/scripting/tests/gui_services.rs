use super::SeenObjects;
use glam::Vec3;

use crate::WorldRef;
use crate::datamodel::RuntimeContext;
use crate::enums::{SCENE_FRAMING_ORBIT, SCENE_RENDER_MANUAL};
use crate::gui::GuiClipRect;
use crate::input::InputEvent;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::reflection::{MemberKind, UDimValue, Variant};
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::tests::{floored_host, host, run_checked, world_attribute};
use crate::world::World;
#[cfg(feature = "navigation")]
use crate::{gui, place};

#[test]
fn unchanged_billboard_offset_preserves_layout_cache() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local part = Object.block({ Parent = world })
        local gui = Instance.new("BillboardGui", part)
        gui.Name = "Caption"
        Instance.new("TextLabel", gui).Text = "caption"
    "#,
        "billboard offset cache",
    );
    let id = world
        .borrow()
        .instances()
        .iter()
        .find(|node| node.name == "Caption")
        .unwrap()
        .id;
    let resolve = || {
        gui::resolve_gui_layout_in_rect(
            world.borrow().instances(),
            id,
            GuiClipRect {
                x: 0.0,
                y: 0.0,
                w: 640.0,
                h: 480.0,
            },
            true,
        );
    };
    resolve();
    crate::gui::GuiLayoutStats::take();
    run_checked(
        &host,
        r#"
        for _, part in world:GetChildren() do
            local gui = part:FindFirstChild("Caption")
            if gui then gui.SizeOffset = Vector2.zero end
        end
    "#,
        "billboard offset cache",
    );
    resolve();
    assert_eq!(crate::gui::GuiLayoutStats::take().passes, 0);
    run_checked(
        &host,
        r#"
        for _, part in world:GetChildren() do
            local gui = part:FindFirstChild("Caption")
            if gui then gui.SizeOffset = Vector2.new(0, 0.5) end
        end
    "#,
        "billboard offset cache",
    );
    resolve();
    assert_eq!(crate::gui::GuiLayoutStats::take().passes, 1);
}

#[test]
fn gui_properties_round_trip() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local playerGui = Instance.new("PlayerUI")
            local screen = Instance.new("ScreenGui", playerGui)
            screen.Name = "Hud"
            screen.Enabled = false

            local frame = Instance.new("Frame", screen)
            frame.Name = "Panel"
            frame.Position = UDim2.new(0.5, -20, 0.25, 7)
            frame.Size = UDim2.new(0, 320, 0, 180)
            frame.AnchorPoint = Vector2.new(0.5, 1)
            frame.Rotation = 15
            frame.BackgroundColor = Color.new(0.1, 0.2, 0.3)
            frame.BackgroundTransparency = 0.25
            frame.BorderColor = Color.new(0.4, 0.5, 0.6)
            frame.BorderSizePixel = 3
            frame.Visible = false
            frame.Active = true
            assert(not frame.Focusable)
            frame.Focusable = true
            frame.FocusScope = Enum.FocusScope.Group
            frame.ArrowKeys = "Vertical"
            assert(frame.FocusScope == Enum.FocusScope.Group and frame.ArrowKeys == Enum.ArrowKeys.Vertical)
            assert(frame.ShowFocusRing)
            frame.ShowFocusRing = false
            frame.ClipsDescendants = true
            frame.ZIndex = 7
            frame.AutomaticSize = Enum.AutomaticSize.X
            frame.BorderMode = Enum.BorderMode.Inset
            frame.InputSink = Enum.InputSink.All
            assert(Enum.InputSink.None.Value == 0)
            assert(Enum.InputSink.Activate.Value == 1)
            assert(Enum.InputSink.All.Value == 100)
            frame.Interactable = false
            assert(frame.GuiState == Enum.GuiState.NonInteractable)
            frame.Interactable = true
            frame.LayoutOrder = 200
            frame.FocusOrder = 3
            frame.SizeConstraint = Enum.SizeConstraint.RelativeXX
            frame.BackgroundTransparency = 0.4
            frame.BackgroundColor = Color.fromRGB(196, 40, 28)
            frame.BorderColor = Color.fromRGB(13, 105, 162)

            assert(frame.Position.X.Scale == 0.5 and frame.Position.X.Offset == -20)
            assert(frame.Position.Y.Scale == 0.25 and frame.Position.Y.Offset == 7)
            assert(frame.Size.X.Offset == 320 and frame.Size.Y.Offset == 180)
            assert(frame.AnchorPoint.X == 0.5 and frame.AnchorPoint.Y == 1)
            assert(frame.Rotation == 15 and math.abs(frame.BackgroundTransparency - 0.4) < 0.001)
            assert(frame.BackgroundColor.R > frame.BackgroundColor.G)
            assert(frame.BorderColor.B > frame.BorderColor.R)
            assert(frame.BorderSizePixel == 3 and not frame.Visible and frame.Active)
            assert(frame.Focusable and not frame.ShowFocusRing)
            assert(frame.ClipsDescendants and frame.ZIndex == 7)
            assert(frame:IsA("GuiObject") and frame:IsA("GuiBase2d"))

            local label = Instance.new("TextLabel", frame)
            label.Name = "Title"
            label.Text = "Asterune"
            label.TextSize = 24
            label.FontWeight = Enum.FontWeight.Regular
            label.TextColor = Color.new(0.9, 0.8, 0.7)
            label.TextTransparency = 0.1
            label.TextWrapped = true
            label.TextXAlignment = Enum.TextXAlignment.Left
            label.TextYAlignment = Enum.TextYAlignment.Bottom
            assert(label.Text == "Asterune" and label.TextSize == 24)
            assert(label.FontWeight == Enum.FontWeight.Regular)
            label.FontWeight = "Bold"
            assert(label.FontWeight == Enum.FontWeight.Bold)
            label.FontStyle = Enum.FontStyle.Italic
            assert(label.FontStyle == Enum.FontStyle.Italic)
            assert(label.FontWeight == Enum.FontWeight.Bold)
            label.TextSize = 20
            assert(label.TextSize == 20)
            assert(math.abs(label.TextColor.G - 0.8) < 0.001)
            assert(math.abs(label.TextTransparency - 0.1) < 0.001)
            assert(label.TextWrapped)
            assert(label.TextXAlignment == Enum.TextXAlignment.Left)
            assert(label.TextYAlignment == Enum.TextYAlignment.Bottom)
            assert(label:IsA("GuiLabel"))

            local button = Instance.new("TextButton", frame)
            button.Name = "Action"
            button.AutoButtonColor = false
            button.Modal = true
            assert(not button.AutoButtonColor and button.Modal)
            assert(button.Focusable)
            frame.NextFocusRight = button
            frame.NextFocusDown = button
            frame.FocusRing = label
            frame.ActiveDescendant = button
            assert(frame.NextFocusRight == button and frame.NextFocusDown == button)
            assert(frame.FocusRing == label and frame.ActiveDescendant == button)
            assert(button:IsA("GuiButton"))
            assert(screen:IsA("GuiLayerCollector"))
            assert(playerGui:IsA("PlayerUI"))
            assert(not screen.Enabled)
            assert(label.Parent == frame and frame.Parent == screen)
            "#,
        "gui-prerequisite-instance-test",
    );

    let world = world.borrow();
    let registry = &world.data_model.reflection;
    for class in ["ScreenGui", "Frame", "TextLabel", "TextButton", "PlayerUI"] {
        assert!(
            registry
                .class(class)
                .is_some_and(|descriptor| descriptor.creatable)
        );
    }
    assert_eq!(
        registry
            .member("Frame", "Position")
            .and_then(|member| member.default.as_ref()),
        Some(&Variant::UDim2([
            UDimValue {
                scale: 0.0,
                offset: 0
            },
            UDimValue {
                scale: 0.0,
                offset: 0
            },
        ]))
    );
    assert!(registry.member("TextLabel", "TextXAlignment").is_some());
    assert!(registry.member("TextButton", "AutoButtonColor").is_some());
    for name in [
        "Active",
        "AnchorPoint",
        "AutomaticSize",
        "BackgroundColor",
        "BackgroundTransparency",
        "BorderColor",
        "BorderMode",
        "BorderSizePixel",
        "ClipsDescendants",
        "Draggable",
        "GuiState",
        "InputSink",
        "Interactable",
        "LayoutOrder",
        "ActiveDescendant",
        "ArrowKeys",
        "FocusOrder",
        "FocusRing",
        "FocusScope",
        "Focusable",
        "NextFocusDown",
        "NextFocusLeft",
        "NextFocusRight",
        "NextFocusUp",
        "Position",
        "Rotation",
        "ShowFocusRing",
        "Size",
        "SizeConstraint",
        "Visible",
        "ZIndex",
    ] {
        assert!(
            registry.member("Frame", name).is_some(),
            "missing GuiObject property {name}"
        );
    }
    for name in [
        "DragBegin",
        "DragStopped",
        "InputBegan",
        "InputChanged",
        "InputEnded",
        "PointerEntered",
        "PointerExited",
        "PointerMoved",
        "MouseWheelBackward",
        "MouseWheelForward",
        "Focused",
        "FocusLost",
    ] {
        assert!(
            registry.member("Frame", name).is_some(),
            "missing GuiObject event {name}"
        );
    }
    assert!(
        registry
            .member("Frame", "Draggable")
            .is_some_and(|member| member.deprecated)
    );
    assert_eq!(
        registry
            .member("Frame", "Focusable")
            .and_then(|member| member.default.as_ref()),
        Some(&Variant::Bool(false))
    );

    let source = place::save_place(world.instances()).unwrap();
    drop(world);
    let loaded = place::load_place(&source).unwrap();
    let panel = loaded.iter().find(|node| node.name == "Panel").unwrap();
    let InstanceComponent::GuiObject(panel) = &panel.component else {
        panic!("Panel did not retain its GUI component");
    };
    assert_eq!(panel.position[0].scale, 0.5);
    assert_eq!(panel.position[0].offset, -20);
    assert_eq!(panel.z_index, 7);
    assert!(panel.focus.focusable);
    assert_eq!(panel.focus.scope, crate::gui::focus::FocusScope::Group);
    assert_eq!(
        panel.focus.arrow_keys,
        crate::gui::focus::ArrowKeys::Vertical
    );
    assert!(!panel.focus.show_ring);
    assert!(panel.clips_descendants);
    assert_eq!(panel.automatic_size, 1);
    assert_eq!(panel.border_mode, 2);
    assert_eq!(panel.input_sink, 100);
    assert!(panel.interactable);
    assert_eq!(panel.layout_order, 200);
    assert_eq!(panel.focus.order, 3);
    assert_eq!(panel.size_constraint, 1);
    assert!(panel.focus.neighbour(1).is_some());
    assert!(panel.focus.neighbour(3).is_some());
    assert!(panel.focus.ring.is_some());
    assert!(panel.focus.active_descendant.is_some());
    let action = loaded.iter().find(|node| node.name == "Action").unwrap();
    let InstanceComponent::GuiObject(action) = &action.component else {
        panic!("Action did not retain its GUI component");
    };
    assert!(action.focus.focusable, "a button keeps its class's focus");
    let title = loaded.iter().find(|node| node.name == "Title").unwrap();
    let InstanceComponent::GuiObject(title) = &title.component else {
        panic!("Title did not retain its GUI component");
    };
    assert_eq!(title.text.as_ref().unwrap().text, "Asterune");
}

#[test]
fn text_box_placeholder_and_pointer_opt_out() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local screen = Instance.new("ScreenGui", Instance.new("PlayerUI"))
            local field = Instance.new("TextBox", screen)
            field.Name = "Composer"
            assert(field.Placeholder == "", "a new box has nothing to say")
            field.Placeholder = "Press / to start chatting"
            field.PlaceholderColor = Color.new(0.8, 0.8, 0.8)
            assert(field.Placeholder == "Press / to start chatting")
            assert(math.abs(field.PlaceholderColor.R - 0.8) < 0.001)

            local label = Instance.new("TextLabel", field)
            label.Name = "Decoration"
            assert(label.CatchesPointer, "elements catch the pointer by default")
            label.CatchesPointer = false
            assert(not label.CatchesPointer)
            "#,
        "placeholder",
    );
    assert!(
        host.drain_logs().is_empty(),
        "the placeholder script must run cleanly"
    );

    let world = world.borrow();
    let field = world
        .instances()
        .iter()
        .find(|node| node.name == "Composer")
        .expect("the box should exist");
    let InstanceComponent::GuiObject(field) = &field.component else {
        panic!("a TextBox must be a GuiObject")
    };
    let text = field.text.as_ref().expect("a TextBox carries text");
    assert_eq!(text.placeholder, "Press / to start chatting");
    assert!((text.placeholder_color[0] - 0.8).abs() < 0.001);
    let label = world
        .instances()
        .iter()
        .find(|node| node.name == "Decoration")
        .expect("the label should exist");
    let InstanceComponent::GuiObject(label) = &label.component else {
        panic!("a TextLabel must be a GuiObject")
    };
    assert!(!label.catches_pointer);
}

#[test]
fn gui_tweens_run_on_tween_scheduler() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
            TweenFrame = Instance.new("Frame")
            TweenFrame.Position = UDim2.fromOffset(0, 0)
            TweenFrame.Size = UDim2.fromOffset(10, 10)
            TweenCompleted = 0
            local tween = game:GetService("Tweens"):Create(
                TweenFrame,
                TweenInfo.new(1, Enum.EasingStyle.Linear, Enum.EasingDirection.Out),
                { Position = UDim2.fromOffset(50, 60), Size = UDim2.fromOffset(30, 40) }
            )
            tween.Completed:Connect(function() TweenCompleted += 1 end)
            tween:Play()
            "#,
        "gui-tween-test",
    );
    host.step(0.5);
    run_checked(
        &host,
        r#"
            assert(TweenFrame.Position.X.Offset == 25, `{TweenFrame.Position}`)
            assert(TweenFrame.Size.X.Offset == 20, `{TweenFrame.Size}`)
            assert(TweenCompleted == 0)
            "#,
        "gui-tween-midpoint-test",
    );
    host.step(0.5);
    run_checked(
        &host,
        r#"
            assert(TweenFrame.Position == UDim2.fromOffset(50, 60), `{TweenFrame.Position}`)
            assert(TweenFrame.Size == UDim2.fromOffset(30, 40), `{TweenFrame.Size}`)
            assert(TweenCompleted == 1)
            "#,
        "gui-tween-completed-test",
    );
}

#[test]
fn script_focus_and_dpad_dispatch_to_host() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let host = ScriptHost::new_client(world.clone(), "Client").unwrap();
    run_checked(
        &host,
        r#"
            local gui = game:GetService("UI")
            NavContainer = Instance.new("Frame")
            NavLeft = Instance.new("TextButton", NavContainer)
            NavRight = Instance.new("TextButton", NavContainer)
            Skipped = Instance.new("TextButton", NavContainer)
            assert(NavLeft.Focusable and NavRight.Focusable)
            NavLeft.FocusOrder = 20
            NavRight.FocusOrder = 10
            Skipped.FocusOrder = -1
            NavLeft.NextFocusRight = NavRight
            NavLost, NavGained = 0, 0
            NavInput = ""
            NavLeft.FocusLost:Connect(function(enterPressed)
                assert(not enterPressed)
                NavLost += 1
            end)
            -- A handler the write wakes may read the service it wrote.
            NavRight.Focused:Connect(function()
                NavGained += 1
                assert(gui.FocusedObject == NavRight and type(gui.FocusVisible) == "boolean")
            end)
            NavLeft.InputBegan:Connect(function(input)
                NavInput = input.UserInputType.Name .. ":" .. input.KeyCode.Name
            end)
            -- The first in Tab order: the lowest positive FocusOrder, shown
            -- with a ring (as the keyboard would).
            gui:FocusFirst(NavContainer)
            assert(gui.FocusedObject == NavRight and gui.FocusVisible)
            assert(NavGained == 1)
            gui.FocusedObject = NavLeft
            assert(gui.FocusedObject == NavLeft and NavLost == 0)
            gui.FocusedObject = NavRight
            assert(NavLost == 1 and NavGained == 2)
            gui.FocusedObject = NavLeft
            assert(not pcall(function() gui.FocusVisible = false end))
            gui.KeyboardNavigation = false
            assert(not gui.KeyboardNavigation)
            gui.KeyboardNavigation = true
            gui.FocusRingThickness = 20
            assert(gui.FocusRingThickness == 8)
            "#,
        "gui-focus-setup",
    );
    assert!(host.drain_logs().is_empty());
    world.borrow_mut().take_ui_commands();
    host.dispatch_input(InputEvent {
        input_type: 12,
        state: 0,
        key_code: 1013,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    });
    world.borrow_mut().begin_frame_events();
    world.borrow_mut().settle_input_actions(1.0 / 60.0);
    host.step(1.0 / 60.0);
    assert_eq!(
        world.borrow_mut().take_ui_commands(),
        vec![crate::world::UiCommand::Move(
            crate::gui::focus::Direction::Right
        )]
    );
    run_checked(
        &host,
        r#"
            assert(NavInput == "Gamepad1:DPadRight")
            "#,
        "gui-focus-assert",
    );
    assert!(host.drain_logs().is_empty());
}

#[test]
fn gui_pointer_signals_dispatch() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            GuiEvents = {}
            local button = Instance.new("TextButton")
            button.Name = "SignalButton"
            button.PointerEntered:Connect(function(x, y)
                table.insert(GuiEvents, "enter:" .. x .. ":" .. y)
            end)
            button.PointerExited:Connect(function(x, y)
                table.insert(GuiEvents, "leave:" .. x .. ":" .. y)
            end)
            button.PointerMoved:Connect(function(x, y)
                table.insert(GuiEvents, "move:" .. x .. ":" .. y)
            end)
            button.MouseWheelForward:Connect(function(x, y)
                table.insert(GuiEvents, "wheel:" .. x .. ":" .. y)
            end)
            button.Pressed:Connect(function(x, y)
                table.insert(GuiEvents, "down:" .. x .. ":" .. y)
            end)
            button.Released:Connect(function(x, y)
                table.insert(GuiEvents, "up:" .. x .. ":" .. y)
            end)
            button.Activated:Connect(function()
                table.insert(GuiEvents, "click")
            end)
            button.InputBegan:Connect(function(input)
                table.insert(GuiEvents, "input-began:" .. input.UserInputType.Name)
            end)
            button.InputChanged:Connect(function(input)
                table.insert(GuiEvents, "input-changed:" .. input.Delta.X)
            end)
            button.InputEnded:Connect(function(input)
                table.insert(GuiEvents, "input-ended:" .. input.UserInputState.Name)
            end)
            "#,
        "gui-signal-setup",
    );

    let button_id = world
        .borrow()
        .instances()
        .iter()
        .find(|node| node.name == "SignalButton")
        .unwrap()
        .id;
    host.fire_gui_pointer_signal(button_id, "PointerEntered", 10, 20);
    host.fire_gui_pointer_signal(button_id, "PointerMoved", 10, 20);
    host.fire_gui_pointer_signal(button_id, "MouseWheelForward", 10, 20);
    host.fire_gui_pointer_signal(button_id, "Pressed", 10, 20);
    host.fire_gui_pointer_signal(button_id, "Released", 11, 21);
    host.fire_gui_signal(button_id, "Activated");
    host.fire_gui_input_signal(
        button_id,
        "InputBegan",
        InputEvent {
            input_type: 0,
            state: 0,
            key_code: 0,
            position: Vec3::new(11.0, 21.0, 0.0),
            delta: Vec3::ZERO,
        },
    );
    host.fire_gui_input_signal(
        button_id,
        "InputChanged",
        InputEvent {
            input_type: 4,
            state: 1,
            key_code: 0,
            position: Vec3::new(12.0, 21.0, 0.0),
            delta: Vec3::new(1.0, 0.0, 0.0),
        },
    );
    host.fire_gui_input_signal(
        button_id,
        "InputEnded",
        InputEvent {
            input_type: 0,
            state: 2,
            key_code: 0,
            position: Vec3::new(12.0, 21.0, 0.0),
            delta: Vec3::ZERO,
        },
    );
    host.fire_gui_pointer_signal(button_id, "PointerExited", 30, 40);
    run_checked(
        &host,
        r#"
            assert(table.concat(GuiEvents, ",") ==
                "enter:10:20,move:10:20,wheel:10:20,down:10:20,up:11:21,click,input-began:MouseButton1,input-changed:1,input-ended:End,leave:30:40")
            "#,
        "gui-signal-assert",
    );

    let registry = &world.borrow().data_model.reflection;
    for name in [
        "PointerEntered",
        "PointerExited",
        "PointerMoved",
        "MouseWheelForward",
        "MouseWheelBackward",
        "Pressed",
        "Released",
        "Activated",
        "InputBegan",
        "InputChanged",
        "InputEnded",
    ] {
        assert_eq!(
            registry
                .member("TextButton", name)
                .map(|member| member.kind),
            Some(MemberKind::Event)
        );
    }
}

#[test]
fn click_detector_fires_from_ancestor() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        &host,
        r#"
            local model = Instance.new("Object", world)
            model.Name = "ClickableModel"

            local part = Object.block({ Parent = model })
            part.Name = "ClickablePart"
            part.Position = Vector3.new(0, 2, 0)
            part:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)

            local click = model:AddComponent(Clickable)
            click.MaxActivationDistance = 10

            world:SetAttribute("ClickMarker", "pending")

            click.Clicked:Connect(function(player)
                world:SetAttribute("ClickMarker", player.Name .. ":" .. player.UserId)
            end)
            "#,
        "click-detector-setup",
    );

    let click_id = {
        let world = world.borrow();
        let part_id = world
            .instances()
            .iter()
            .find(|node| node.name == "ClickablePart")
            .unwrap()
            .id;
        let click_id = world
            .instances()
            .iter()
            .find(|node| node.name == "ClickableModel")
            .unwrap()
            .id;
        assert_eq!(world.clickable_for_part(part_id, 9.99), Some(click_id));
        assert_eq!(world.clickable_for_part(part_id, 10.0), None);
        click_id
    };

    host.fire_clicked(click_id, 7).unwrap();

    let world = world.borrow();
    let marker = world_attribute(&world, "ClickMarker").unwrap();
    assert!(matches!(&marker, Variant::String(value) if value == "alice:7"));
}

#[test]
fn clickable_hover_signals_fire_with_player() {
    let (world, host) = host();
    world.borrow_mut().add_player(7, "alice");
    run_checked(
        &host,
        r#"
            local part = Object.block({ Parent = world })
            part.Name = "Hovered"
            local click = part:AddComponent(Clickable)
            world:SetAttribute("Heard", "")
            local function hear(what, player)
                world:SetAttribute("Heard", world:GetAttribute("Heard") .. what .. player.Name .. " ")
            end
            click.HoverEnter:Connect(function(player) hear("enter:", player) end)
            click.HoverLeave:Connect(function(player) hear("leave:", player) end)
            "#,
        "clickable-hover",
    );
    let id = world
        .borrow()
        .instances()
        .iter()
        .find(|node| node.name == "Hovered")
        .unwrap()
        .id;
    host.set_click_hover(7, Some(id));
    host.set_click_hover(7, Some(id));
    host.set_click_hover(7, None);
    let world = world.borrow();
    let heard = world_attribute(&world, "Heard").unwrap();
    assert!(
        matches!(&heard, Variant::String(value) if value == "enter:alice leave:alice "),
        "{heard:?}"
    );
}

#[test]
fn script_output_is_typed_and_drainable() {
    let (_world, host) = host();
    host.run(
        r#"
            print("hello", 42)
            warn("careful")
            error("broken")
            "#,
        "console-log-test",
    )
    .unwrap();
    let logs = host.drain_logs();
    assert_eq!(logs[0].level, ScriptLogLevel::Output);
    assert_eq!(logs[0].message, "hello 42");
    assert_eq!(logs[1].level, ScriptLogLevel::Warning);
    assert_eq!(logs[2].level, ScriptLogLevel::Error);
    assert!(host.drain_logs().is_empty());
}

#[test]
fn sound_service_defaults() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local sound = game:GetService("Audio")
            assert(sound.ClassName == "Audio" and sound:IsA("Instance"))
            local mix = game:GetService("Settings").Audio
            assert(mix.DopplerScale == 1)
            assert(mix.DistanceFactor == 1)
            assert(mix.RolloffScale == 1)
            assert(mix.AmbientReverb == "NoReverb")
            assert(sound.Listener == nil, "heard from the camera")

            mix.DopplerScale = -2
            mix.DistanceFactor = 0
            mix.RolloffScale = 1.5
            sound.MasterVolume = 2
            mix.AmbientReverb = Enum.ReverbType.Cave
            assert(mix.DopplerScale == 0 and mix.DistanceFactor > 0)
            assert(mix.RolloffScale == 1.5 and sound.MasterVolume == 1)
            assert(mix.AmbientReverb == "Cave")

            local part = Object.block({ Parent = world })
            sound.Listener = part
            assert(sound.Listener == part)
            assert(not pcall(function() sound.Listener = Transform.new() end), "an Object")
            "#,
        "sound-service",
    );

    let world = world.borrow();
    let id = world.data_model.get_service(ClassId::Audio).unwrap();
    let InstanceComponent::Audio(sound) = &world.node(id).unwrap().component else {
        panic!("Audio component missing");
    };
    assert_eq!(sound.ambient_reverb, 9);
    assert!(sound.listener.is_some());

    let registry = &world.data_model.reflection;
    assert!(registry.member("Audio", "Listener").is_some());
    assert!(registry.member("Audio", "SetListener").is_none());
    assert!(
        registry.member("Audio", "AmbientReverb").is_none(),
        "a project setting"
    );
}

#[test]
fn sound_service_has_instance_tree_api() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local sound = game:GetService("Audio")
            assert(#sound:GetChildren() == 0, "starts empty")
            local group = Instance.new("SoundGroup")
            group.Name = "Music"
            group.Parent = sound
            local track = Instance.new("Sound")
            track.Name = "Theme"
            track.Parent = group
            assert(#sound:GetChildren() == 1 and sound:GetChildren()[1] == group)
            assert(#sound:GetDescendants() == 2, "the group and the sound under it")
            assert(sound:FindFirstChild("Music") == group)
            assert(sound:FindFirstChild("Theme") == nil, "not recursive by default")
            assert(sound:FindFirstChild("Theme", true) == track)
            assert(sound:FindFirstChildOfClass("SoundGroup") == group)
            assert(group:IsDescendantOf(sound))
            "#,
        "sound-service-tree",
    );
}

#[test]
fn sound_lua_api() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local group = Instance.new("SoundGroup")
            group.Volume = 0.25
            local sound = Instance.new("Sound", world)
            sound.Asset = "file:///tmp/test.wav"
            sound.Volume = 2
            sound.PlaybackSpeed = 1.5
            sound.Looped = true
            sound.RolloffMinDistance = 4
            sound.RolloffMaxDistance = 40
            sound.RollOffMode = Enum.RollOffMode.Linear
            sound.SoundGroup = group
            played, paused, stopped = 0, 0, 0
            sound.Played:Connect(function() played = played + 1 end)
            sound.Paused:Connect(function() paused = paused + 1 end)
            sound.Stopped:Connect(function() stopped = stopped + 1 end)
            sound:Play()
            assert(sound.Playing)
            sound:Pause()
            assert(not sound.Playing)
            sound:Resume()
            assert(sound.Playing)
            sound:Stop()
            assert(not sound.Playing and sound.PlaybackPosition == 0)
            assert(played == 2 and paused == 1 and stopped == 1)
            assert(not pcall(function() sound.Playing = true end))
            assert(sound.SoundGroup == group)
            assert(sound.RollOffMode == Enum.RollOffMode.Linear)
            "#,
        "sound-instance",
    );

    let world = world.borrow();
    let sound = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::Sound)
        .unwrap();
    let InstanceComponent::Sound(sound) = &sound.component else {
        panic!("Sound component missing");
    };
    assert_eq!(sound.sound_id, "file:///tmp/test.wav");
    assert_eq!(sound.volume, 2.0);
    assert_eq!(sound.pitch, 1.5);
    assert!(sound.looped);
    assert_eq!(sound.play_count, 1);
    assert_eq!(sound.rolloff_mode, 1);
    assert!(sound.sound_group.is_some());
}

#[test]
fn sound_step_fires_ended_and_looped() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            endedSound = Instance.new("Sound", world)
            ended = 0
            endedSound.Ended:Connect(function() ended = ended + 1 end)
            loopedSound = Instance.new("Sound", world)
            loopedSound.Looped = true
            looped = 0
            assert(type(loopedSound.Looped) == "boolean" and loopedSound.Looped)
            loopedSound.DidLoop:Connect(function() looped = looped + 1 end)
            "#,
        "sound-lifecycle-setup",
    );
    {
        let mut world = world.borrow_mut();
        let ids = world
            .instances()
            .iter()
            .filter(|node| node.class == ClassId::Sound)
            .map(|node| node.id)
            .collect::<Vec<_>>();
        for id in ids {
            let node = world.node_mut(id).unwrap();
            let InstanceComponent::Sound(sound) = &mut node.component else {
                unreachable!();
            };
            sound.sound_length = 0.05;
        }
    }
    run_checked(
        &host,
        r#"
            endedSound:Play()
            loopedSound:Play()
            "#,
        "sound-lifecycle-play",
    );
    host.step(0.1);
    run_checked(
        &host,
        r#"
            assert(ended == 1)
            assert(looped == 1)
            assert(not endedSound.Playing)
            assert(loopedSound.Playing)
            assert(loopedSound.PlaybackPosition < 0.05)
            "#,
        "sound-lifecycle-check",
    );
}

#[test]
fn finished_one_shot_replays_from_start() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            shot = Instance.new("Sound", world)
            plays = 0
            shot.Played:Connect(function() plays = plays + 1 end)
            "#,
        "replay-setup",
    );
    {
        let mut world = world.borrow_mut();
        let id = world
            .instances()
            .iter()
            .find(|node| node.class == ClassId::Sound)
            .unwrap()
            .id;
        let node = world.node_mut(id).unwrap();
        let InstanceComponent::Sound(sound) = &mut node.component else {
            unreachable!();
        };
        sound.sound_length = 0.05;
    }

    run_checked(&host, "shot:Play()", "replay-first");
    host.step(0.1);
    run_checked(
        &host,
        r#"
            assert(not shot.Playing, "it ends")
            assert(math.abs(shot.PlaybackPosition - 0.05) < 1e-6, "parked at the end, got "
                .. tostring(shot.PlaybackPosition))
            shot:Play()
            assert(shot.Playing and shot.PlaybackPosition == 0,
                "Play rewinds, got " .. tostring(shot.PlaybackPosition))
            "#,
        "replay-second",
    );
    host.step(0.02);
    run_checked(
        &host,
        r#"
            shot:Pause()
            local held = shot.PlaybackPosition
            assert(held > 0, "paused mid-sound")
            shot:Resume()
            assert(shot.PlaybackPosition == held, "Resume does not rewind")
            -- Play, Play again, and Resume (heard as Played).
            assert(plays == 3, `Played fired {plays} times`)
            "#,
        "replay-resume",
    );
}

#[test]
fn server_scripts_auto_start() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local scriptService = game:GetService("Server")
            local serverScript = Instance.new("Script", scriptService)
            serverScript.Name = "AutoBoot"
            serverScript.Source = [[
                world:SetAttribute("AutoBootParent", script.Parent.ClassName)
            ]]
            "#,
        "script-auto-setup",
    );
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    let world_ref = world.borrow();
    let Some(Variant::String(value)) = world_attribute(&world_ref, "AutoBootParent") else {
        panic!("the auto-booted script left its marker");
    };
    assert_eq!(value, "Server");
}

#[test]
fn local_scripts_run_on_client_only() {
    let world = WorldRef::new(World::new());
    let server = ScriptHost::new(world.clone(), "Split").unwrap();
    server
        .run(
            r#"
                local localScript = Instance.new("Script", game:GetService("Client"))
                localScript.StartsEarly = true
                localScript.Source = [[
                    world:SetAttribute("ClientOnlyMarker", true)
                ]]
                "#,
            "local-script-setup",
        )
        .unwrap();
    server.step(1.0 / 60.0);
    assert!(world_attribute(&world.borrow(), "ClientOnlyMarker").is_none());

    let client = ScriptHost::new_client(world.clone(), "Split").unwrap();
    client.step(1.0 / 60.0);
    assert!(world_attribute(&world.borrow(), "ClientOnlyMarker").is_some());
}

#[test]
fn require_caches_result() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local module = Instance.new("ModuleScript", game:GetService("Shared"))
            module.Source = [[
                _G.moduleRunCount = (_G.moduleRunCount or 0) + 1
                return { answer = 42, scriptName = script.Name }
            ]]
            local first = require(module)
            local second = require(module)
            assert(first == second)
            assert(first.answer == 42)
            assert(first.scriptName == "ModuleScript")
            assert(_G.moduleRunCount == 1)
            "#,
        "module-require",
    );
}

#[test]
fn require_finds_modules_by_home_path() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local combat = Instance.new("Folder", game:GetService("Shared"))
        combat.Name = "Combat"
        local weapons = Instance.new("ModuleScript", combat)
        weapons.Name = "Weapons"
        weapons.Source = "return { damage = 10 }"
        local rules = Instance.new("ModuleScript", game:GetService("Server"))
        rules.Name = "Rules"
        rules.Source = "return { rounds = 3 }"
        local hud = Instance.new("ModuleScript", game:GetService("Client"))
        hud.Name = "Hud"
        hud.Source = "return { shown = true }"

        assert(require("@shared/Combat/Weapons") == require(weapons), "the same module, cached once")
        assert(require("@shared/Combat/Weapons").damage == 10)
        assert(require("@server/Rules").rounds == 3)
        assert(require("@client/Hud").shown)
        local ok, problem = pcall(require, "@shared/Combat/Armour")
        assert(not ok and string.find(tostring(problem), "Shared.Combat has no Armour", 1, true), tostring(problem))
        "#,
        "home-paths",
    );
}

#[test]
fn module_requires_resolve_relative_paths_and_aliases() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local root = Instance.new("Folder", game:GetService("Shared"))
        root.Name = "Program"
        local app = Instance.new("Folder", root)
        app.Name = "app"
        local ui = Instance.new("Folder", root)
        ui.Name = "ui"
        local tokens = Instance.new("ModuleScript", ui)
        tokens.Name = "Tokens"
        tokens.Source = "return { gap = 8 }"
        local view = Instance.new("ModuleScript", ui)
        view.Name = "View"
        view.Source = [[
            local Tokens = require("./Tokens")
            local later = function() return require("./Tokens") end
            return { gap = Tokens.gap, later = later }
        ]]
        local main = Instance.new("ModuleScript", app)
        main.Name = "Main"
        main.Source = [[
            local View = require("../ui/View")
            local Same = require("@program/ui/View")
            assert(View == Same, "one module, however it is named")
            return View
        ]]
        _G.main = main
        "#,
        "relative-setup",
    );
    {
        let mut world = world.borrow_mut();
        let shared = world.data_model.get_service(ClassId::Shared).unwrap();
        let program = world
            .instances()
            .find_first_child(shared, "Program", false)
            .unwrap();
        world.set_require_alias("@program", program);
    }
    run_checked(
        &host,
        r#"
        local View = require(_G.main)
        assert(View.gap == 8)
        -- Run from here, a function the View module defined still finds its
        -- own siblings: a relative path starts from the module that wrote it.
        assert(View.later().gap == 8)
        assert(require("@program/ui/Tokens") == View.later())
        local ok, problem = pcall(require, "./Tokens")
        assert(not ok and string.find(tostring(problem), "only a script's own code", 1, true), tostring(problem))
        local missing, why = pcall(require, "@program/ui/Nope")
        assert(not missing and string.find(tostring(why), "has no Nope", 1, true), tostring(why))
        "#,
        "relative-requires",
    );
}

#[test]
fn script_context_reports_lifecycle_stats() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local scriptService = game:GetService("Server")
            local serverScript = Instance.new("Script", scriptService)
            serverScript.Source = "ContextMarker = true"
            "#,
        "script-context-setup",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            local stats = game:GetService("Scripts"):GetScriptStats()
            assert(stats.Identity == "Server")
            assert(stats.StartedScripts >= 1)
            assert(game:GetService("Scripts"):GetRunningScriptCount() >= 1)
            "#,
        "script-context-check",
    );
}

#[test]
fn script_source_round_trips() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local scriptService = game:GetService("Server")
            local module = Instance.new("ModuleScript", scriptService)
            module.Name = "SharedMath"
            module.Source = "return { value = 123 }"
            local script = Instance.new("Script", scriptService)
            script.Name = "Boot"
            script.Disabled = true
            script.Source = "print('boot')"
            "#,
        "script-place-setup",
    );
    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let boot = loaded
        .iter()
        .find(|node| node.name == "Boot")
        .expect("script was saved");
    let InstanceComponent::Script(script) = &boot.component else {
        panic!("script component missing");
    };
    assert_eq!(script.source, "print('boot')");
    assert!(script.disabled);
    let module = loaded
        .iter()
        .find(|node| node.name == "SharedMath")
        .expect("module was saved");
    assert_eq!(module.class, ClassId::ModuleScript);
}

#[test]
fn remote_event_and_function_bridge() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            remoteEvent = Instance.new("RemoteEvent", game:GetService("Shared"))
            remoteFunction = Instance.new("RemoteFunction", game:GetService("Shared"))
            remoteEvent.OnServerEvent:Connect(function(player, value)
                receivedPlayer = player.UserId
                receivedValue = value
                remoteEvent:FireAllClients("ack", value)
            end)
            remoteFunction.OnServerInvoke = function(player, value)
                return value * 2, player.UserId
            end
            remoteEvent.OnClientEvent:Connect(function(value)
                receivedClientValue = value
            end)
            "#,
        "remotes",
    );
    let (event, function) = {
        let world = world.borrow();
        let storage = world.data_model.get_service(ClassId::Shared).unwrap();
        (
            world
                .instances()
                .find_first_child_of_class(storage, ClassId::RemoteEvent, false)
                .unwrap(),
            world
                .instances()
                .find_first_child_of_class(storage, ClassId::RemoteFunction, false)
                .unwrap(),
        )
    };
    host.fire_remote_event(
        event,
        42,
        &[asterune_game_protocol::RemoteValue::Number(7.0)],
    )
    .unwrap();
    let globals = host.lua.globals();
    assert_eq!(globals.get::<i64>("receivedPlayer").unwrap(), 42);
    assert_eq!(globals.get::<f64>("receivedValue").unwrap(), 7.0);
    host.fire_remote_client_event(event, &[asterune_game_protocol::RemoteValue::Number(9.0)])
        .unwrap();
    assert_eq!(globals.get::<f64>("receivedClientValue").unwrap(), 9.0);
    let result = invoke_over_network(
        &host,
        function,
        Some(42),
        &[asterune_game_protocol::RemoteValue::Number(6.0)],
    )
    .unwrap();
    assert_eq!(
        result,
        vec![
            asterune_game_protocol::RemoteValue::Number(12.0),
            asterune_game_protocol::RemoteValue::Number(42.0),
        ]
    );
    host.run(
            "remoteFunction.OnClientInvoke = function(value) return value + 1 end; remoteEvent:FireServer('client')",
            "client-remotes",
        )
        .unwrap();
    assert_eq!(
        invoke_over_network(
            &host,
            function,
            None,
            &[asterune_game_protocol::RemoteValue::Number(4.0)],
        )
        .unwrap(),
        vec![asterune_game_protocol::RemoteValue::Number(5.0)]
    );
    let mut outbound = world.borrow_mut().drain_remote_messages();
    outbound.extend(host.drain_remote_messages());
    assert_eq!(outbound.len(), 2);
    assert_eq!(outbound[0].instance_id, event);
    assert_eq!(outbound[0].player_id, None);
}

#[test]
fn remote_callback_budget() {
    let (world, host) = host();
    host.set_instruction_budget(100_000);
    run_checked(
        &host,
        r#"
            budgetedRemote = Instance.new("RemoteFunction", game:GetService("Shared"))
            budgetedRemote.OnServerInvoke = function() while true do end end
            "#,
        "budgeted-remote",
    );
    let function = {
        let world = world.borrow();
        let storage = world.data_model.get_service(ClassId::Shared).unwrap();
        world
            .instances()
            .find_first_child_of_class(storage, ClassId::RemoteFunction, false)
            .unwrap()
    };
    let error = invoke_over_network(&host, function, Some(42), &[]).unwrap_err();
    assert!(error.contains("Game script timeout"), "got: {error}");

    host.run(
        "budgetedRemote.OnServerInvoke = function() return 7 end",
        "budgeted-remote-recovery",
    )
    .unwrap();
    assert_eq!(
        invoke_over_network(&host, function, Some(42), &[]).unwrap(),
        vec![asterune_game_protocol::RemoteValue::Number(7.0)]
    );
}

fn invoke_over_network(
    host: &ScriptHost,
    function: InstanceId,
    player_id: Option<i64>,
    arguments: &[asterune_game_protocol::RemoteValue],
) -> std::result::Result<Vec<asterune_game_protocol::RemoteValue>, String> {
    let call_id = host.begin_remote_invocation(function, player_id, arguments);
    for _ in 0..120 {
        if let Some(finished) = host
            .drain_remote_invocation_results()
            .into_iter()
            .find(|finished| finished.call_id == call_id)
        {
            return finished.result;
        }
        host.step_simulation(1.0 / 60.0);
    }
    panic!("the RemoteFunction callback did not answer within two seconds");
}

#[test]
fn free_chunk_script_global_is_instance() {
    let (world, host) = host();

    let live_script = |world: &WorldRef| -> Option<InstanceId> {
        let world = world.borrow();
        let world_root = world.world_root_id();
        world
            .instances()
            .children(world_root)
            .into_iter()
            .find(|&id| {
                world
                    .node(id)
                    .is_some_and(|node| node.class == ClassId::Script)
            })
    };

    run_checked(
        &host,
        r#"
            assert(script ~= nil, "script is present")
            assert(script:IsA("Script"), "script IsA Script")
            assert(script:IsA("LuaSourceContainer"), "script IsA a base class")
            assert(script:IsA("Instance"), "script IsA Instance")
            assert(script.ClassName == "Script", "ClassName is Script")
            assert(script.Name == "Script", "Name is Script")
            assert(script.Parent == world, "parented under World")

            assert(#script:GetChildren() == 0, "no children yet")
            local marker = Instance.new("Folder")
            marker.Name = "Marker"
            marker.Parent = script
            assert(#script:GetChildren() == 1, "child was parented to script")
            assert(script:FindFirstChild("Marker") == marker, "FindFirstChild works")

            a02_ok = true
            "#,
        "a02-free",
    );
    assert!(
        host.lua.globals().get::<bool>("a02_ok").unwrap(),
        "SI-A02 free-chunk completion marker should be true"
    );

    let first = live_script(&world).expect("a real Script under world");
    assert_eq!(
        world.borrow().instances().children(first).len(),
        1,
        "the real child lives on the real Script node"
    );

    host.run("script:Destroy()", "a02-destroy").unwrap();
    run_checked(
        &host,
        r#"
            assert(script:IsA("Script"), "fallback is live again")
            assert(#script:GetChildren() == 0, "fresh script has no children")
            a02_again = true
            "#,
        "a02-again",
    );
    assert!(
        host.lua.globals().get::<bool>("a02_again").unwrap(),
        "SI-A02 re-allocation completion marker should be true"
    );
    let second = live_script(&world).expect("a fresh Script under world");
    assert_ne!(
        first, second,
        "the destroyed Script was replaced, not reused"
    );

    assert!(host.drain_logs().is_empty(), "no script errors logged");
}

#[test]
fn place_id_and_job_id() {
    let (_world, host) = host();

    run_checked(
        &host,
        r#"
            assert(game.PlaceId == 0, "default PlaceId is 0")
            assert(game.ServerId == "", "default ServerId is empty")
            a04_default = true
            "#,
        "a04-default",
    );
    assert!(host.lua.globals().get::<bool>("a04_default").unwrap());

    host.world_ref()
        .borrow_mut()
        .places_mut()
        .set_place_id(1_818_271_547);
    host.world_ref()
        .borrow_mut()
        .set_server_id("6b3f2c1e-0a4d-4e91-9f2a-77c0d5b1e832");
    assert_eq!(host.world_ref().borrow().places().place_id(), 1_818_271_547);
    assert_eq!(
        host.world_ref().borrow().server_id(),
        "6b3f2c1e-0a4d-4e91-9f2a-77c0d5b1e832"
    );

    run_checked(
        &host,
        r#"
            assert(game.PlaceId == 1818271547, "PlaceId reflects config")
            assert(game.ServerId == "6b3f2c1e-0a4d-4e91-9f2a-77c0d5b1e832",
                "ServerId reflects config")
            a04_configured = true
            "#,
        "a04-configured",
    );
    assert!(host.lua.globals().get::<bool>("a04_configured").unwrap());

    assert!(host.drain_logs().is_empty(), "no script errors logged");
}

#[test]
fn server_only_members_gated() {
    let client_world = WorldRef::new(World::new());
    let client = ScriptHost::new_client(client_world.clone(), "Client").unwrap();
    client
            .run(
                r#"
                local okStore, storeErr = pcall(function()
                    return game:GetService("Storage"):Open("Coins")
                end)
                assert(not okStore, "client storage access must fail")
                assert(
                    string.find(tostring(storeErr), "storage can't be opened from a client", 1, true) ~= nil,
                    "the refusal should say why, got: " .. tostring(storeErr)
                )

                local http = game:GetService("Http")
                http.HttpEnabled = true
                local okHttp, httpErr = pcall(function()
                    return http:Request({ Url = "https://example.com" })
                end)
                assert(not okHttp, "client Http egress needs ClientHttp")
                assert(
                    string.find(tostring(httpErr), "does not allow ClientHttp", 1, true) ~= nil,
                    "the refusal names the capability, got: " .. tostring(httpErr)
                )
                clientDenied = true
                "#,
                "a03-client",
            )
            .unwrap();
    assert!(
        client.lua.globals().get::<bool>("clientDenied").unwrap(),
        "SI-A03 client-denied completion marker should be true"
    );
    assert!(client.drain_logs().is_empty(), "no script errors logged");

    let (_server_world, server) = host();
    server
        .run(
            r#"
                local store = game:GetService("Storage"):Open("Coins")
                assert(store ~= nil, "server storage access must succeed")
                serverAllowed = true
                "#,
            "a03-server",
        )
        .unwrap();
    assert!(
        server.lua.globals().get::<bool>("serverAllowed").unwrap(),
        "SI-A03 server-allowed completion marker should be true"
    );
    assert!(server.drain_logs().is_empty(), "no script errors logged");
}

#[cfg(feature = "navigation")]
#[test]
fn services_lua_surface() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
            local Players = game:GetService("Players")
            local player = Players:CreateLocalPlayer(99, "Tester")
            assert(player.UserId == 99)

            local Lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
            Lighting.ColorShift_Top = Color.fromRGB(10, 20, 30)
            Lighting.ColorShift_Bottom = Color.fromRGB(30, 20, 10)
            Lighting.ExposureCompensation = 1.25
            Lighting.ShadowColor = Color.fromRGB(40, 50, 60)
            assert(math.abs(Lighting.ExposureCompensation - 1.25) < 0.001)


            local part = Object.block({ Parent = world })
            local Tags = game:GetService("Tags")
            TagsAdded = 0
            Tags:GetAddedSignal("objective"):Connect(function(instance)
                assert(instance == part)
                TagsAdded += 1
            end)
            part:AddTag("objective")
            assert(part:HasTag("objective"))
            assert(#Tags:GetTagged("objective") == 1)
            assert(part:GetTags()[1] == "objective")
            part:RemoveTag("objective")
            assert(not part:HasTag("objective"))

            local Tweens = game:GetService("Tweens")
            local tweenInfo = TweenInfo.new(0.1, Enum.EasingStyle.Quad, Enum.EasingDirection.Out)
            assert(tweenInfo.EasingStyle == Enum.EasingStyle.Quad)
            local tween = Tweens:Create(part:GetComponent(Renderable), tweenInfo, { Transparency = 0.5 })
            assert(tween.PlaybackState.Name == "Begin")
            tween:Play()
            assert(tween.PlaybackState.Name == "Playing")

            local Physics = game:GetService("Physics")
            Physics:CreateCollisionGroup("NoPlayers")
            part:GetComponent(Collider).CollisionGroup = "NoPlayers"
            assert(part:GetComponent(Collider).CollisionGroup == "NoPlayers")
            Physics:CollisionGroupSetCollidable("Default", "NoPlayers", false)
            assert(not Physics:CollisionGroupsAreCollidable("Default", "NoPlayers"))

            local Navigation = game:GetService("Navigation")
            local path = Navigation:CreatePath()
            path:ComputeAsync(Vector3.new(0, 0, 0), Vector3.new(4, 0, 0))
            assert(path.Status.Name == "Success")
            local waypoints = path:GetWaypoints()
            assert(#waypoints == 2)
            assert(waypoints[1].Position == Vector3.new(0, 0, 0))
            assert(waypoints[1].Action == Enum.PathWaypointAction.Walk)

            local decoded = json.decode(json.encode({
                score = 43,
                active = true,
                tags = {"alpha", "beta"},
            }))
            assert(decoded.score == 43)
            assert(decoded.active == true)
            assert(decoded.tags[2] == "beta")

            local Storage = game:GetService("Storage")
            local store = Storage:Open("scores")
            store:Set("Tester", 42)
            assert(store:Get("Tester") == 42)
            assert(store:Update("Tester", function(old) return old + 1 end) == 43)
            store:Delete("Tester")
            assert(store:Get("Tester") == nil)

            local chatted = false
            local Chat = game:GetService("Chat")
            Chat.Chatted:Connect(function(origin, message)
                assert(origin == part and message == "hello")
                chatted = true
            end)
            Chat:Chat(part, "hello")
            assert(chatted)
            local anchor, lift = Chat:GetBubbleAnchor(part)
            assert(anchor == part and lift > 0, "a plain part's bubble hangs over its top")
            Chat.Bubble = "ui/Bubble"
            assert(Chat.Bubble == "ui/Bubble")
            Chat.Bubble = ""
            local Prompts = game:GetService("Prompts")
            Prompts.Card = "ui/Card"
            assert(Prompts.Card == "ui/Card")
            Prompts.Card = ""

            local MarketplaceService = game:GetService("MarketplaceService")
            local prompted = false
            MarketplaceService.PromptPurchaseFinished:Connect(function(p, assetId, purchased)
                assert(p == player and assetId == 456 and purchased)
                prompted = true
            end)
            assert(MarketplaceService:PlayerOwnsAsset(player, 456))
            MarketplaceService:PromptPurchase(player, 456)
            assert(prompted)

            local model = game:GetService("Assets"):LoadModel(789)
            assert(model.ClassName == "Model" and model.Name == "Asset789")

            local Input = game:GetService("Input")
            assert(#Input:GetDevices() == 2)
            "#,
        "gui-services",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        "assert(TagsAdded == 1, `the added signal fired {TagsAdded} times`)",
        "gui-tags",
    );
    host.finish_navigation();
    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let players = loaded
        .iter()
        .find(|node| node.class == ClassId::Players)
        .expect("Players should survive place round trip");
    let InstanceComponent::PlayersService(players) = &players.component else {
        panic!("Players component should survive place round trip");
    };
    assert_eq!(players.max_players, 50);
}

#[test]
fn chat_service() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            world:SetAttribute("SI_B08_Chat_Marker", "")
            local origin = Object.block({ Parent = world })
            origin.Name = "ChatOrigin"
            game:GetService("Chat").Chatted:Connect(function(part, message, color)
                assert(part == origin)
                world:SetAttribute("SI_B08_Chat_Marker", message .. ":" .. color.Name)
            end)
            game:GetService("Chat"):Chat(origin, "hello", Enum.BubbleColor.Green)
            "#,
        "si-b08-chat-service",
    );

    let world_ref = world.borrow();
    let marker = world_attribute(&world_ref, "SI_B08_Chat_Marker").unwrap();
    assert!(matches!(
        &marker,
        Variant::String(value) if value == "hello:Green"
    ));
    let world = world.borrow();
    let queued: Vec<_> = world.bubbles().since(0).collect();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].message, "hello");
    assert_eq!(queued[0].color, crate::world_api::BubbleColor::Green);
}

#[test]
#[cfg(feature = "ui")]
fn text_service_metrics() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local text = game:GetService("Text")
            local narrow = text:GetTextSize("iiii", 24, Enum.FontWeight.Regular, Vector2.new(1000, 1000))
            local wide = text:GetTextSize("WWWW", 24, Enum.FontWeight.Regular, Vector2.new(1000, 1000))
            assert(wide.X > narrow.X * 2, "font must be proportionally measured")

            local unwrapped = text:GetTextSize("hello world", 18, Enum.FontWeight.Regular, Vector2.new(1000, 1000))
            local wrapped = text:GetTextSize("hello world", 18, Enum.FontWeight.Regular, Vector2.new(unwrapped.X * 0.6, 1000))
            assert(wrapped.X < unwrapped.X, "word wrapping must reduce the measured width")
            assert(wrapped.Y >= 36, "word wrapping must add a line")
            assert(text:GetTextSize("a\nb", 18, Enum.FontWeight.Regular, Vector2.new(1000, 1000)).Y == 41)

            world:SetAttribute("SI_B09_Text_Metrics_Marker", true)
            "#,
        "si-b09-text-service",
    );
    let world = world.borrow();
    assert!(matches!(
        world_attribute(&world, "SI_B09_Text_Metrics_Marker"),
        Some(Variant::Bool(true))
    ));
}

#[test]
fn noop_property_write_skips_layout() {
    use crate::gui::GuiLayoutStats;

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let host = ScriptHost::new_client(world.clone(), "Idle").unwrap();
    host.set_gui_viewport((1280, 720));
    run_checked(
        &host,
        r#"
        local player = game:GetService("Players"):CreateLocalPlayer(1, "Tester")
        local screen = Instance.new("ScreenGui")
        screen.Parent = player:WaitForChild("UI")
        for index = 1, 40 do
            local frame = Instance.new("Frame")
            frame.Name = "Row" .. index
            frame.Size = UDim2.new(1, 0, 0, 32)
            frame.Position = UDim2.new(0, 0, 0, (index - 1) * 32)
            frame.Parent = screen
        end
        _G.row = screen:FindFirstChild("Row1")
        _G.width = _G.row.AbsoluteSize.X
        "#,
        "gui-idle-writes-setup",
    );

    let repeated = {
        let before = GuiLayoutStats::peek();
        run_checked(
            &host,
            r#"
            for _ = 1, 20 do
                _G.row.Visible = true
                _G.row.BackgroundTransparency = 0
                _G.row.Position = UDim2.new(0, 0, 0, 0)
            end
            local _ = _G.row.AbsoluteSize.X
            "#,
            "gui-idle-writes-repeat",
        );
        GuiLayoutStats::peek().since(before)
    };
    assert_eq!(
        repeated.passes, 0,
        "twenty restatements of the same values, and the layout still stands"
    );

    let real = {
        let before = GuiLayoutStats::peek();
        run_checked(
            &host,
            r#"
            _G.row.Visible = false
            local _ = _G.row.AbsoluteSize.X
            "#,
            "gui-idle-writes-change",
        );
        GuiLayoutStats::peek().since(before)
    };
    assert_eq!(
        real.passes, 1,
        "a real change is a real relayout, exactly once"
    );
}

#[test]
fn scene_frame_configured_from_script() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local screen = Instance.new("ScreenGui", Instance.new("PlayerUI"))
        local scene = Instance.new("SceneFrame", screen)
        scene.Name = "Preview"
        scene.Size = UDim2.fromOffset(120, 120)

        assert(scene.Framing == Enum.SceneFraming.Fit)
        assert(scene.RenderMode == Enum.SceneRenderMode.OnChange)
        assert(scene.Environment)
        assert(scene.Resolution == 1)

        local ball = Object.block({ Parent = scene })
        ball:GetComponent(Geometry).Shape = Enum.Shape.Ball
        ball:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
        ball.Position = Vector3.new(10, 0, -5)
        ball:GetComponent(Renderable).Material = Enum.Material.Metal

        local centre, size = scene:GetContentBounds()
        assert(centre.X == 10 and centre.Y == 0 and centre.Z == -5, tostring(centre))
        assert(size.X == 4 and size.Y == 4 and size.Z == 4, tostring(size))

        scene.Framing = Enum.SceneFraming.Orbit
        scene.OrbitSpeed = 45
        scene.FieldOfView = 22
        scene.FramingPadding = 1.5
        scene.Ambient = Color.new(0.1, 0.12, 0.2)
        scene.LightColor = Color.new(1, 0.9, 0.8)
        scene.LightDirection = Vector3.new(0, -2, 0)
        scene.LightBrightness = 3
        scene.Tint = Color.new(1, 0.5, 0.25)
        scene.TintTransparency = 0.4
        scene.Resolution = 2
        scene.RenderMode = Enum.SceneRenderMode.Manual
        scene.CameraTransform = Transform.new(1, 2, 3)

        assert(scene.FieldOfView == 22)
        assert(scene.OrbitSpeed == 45)
        assert(scene.FramingPadding == 1.5)
        assert(scene.LightBrightness == 3)
        assert(scene.Resolution == 2)
        assert(math.abs(scene.TintTransparency - 0.4) < 0.001)
        assert(math.abs(scene.LightDirection.Y + 1) < 0.001, tostring(scene.LightDirection))
        assert(scene.CameraTransform.Position.X == 1)
        assert(scene.Framing == Enum.SceneFraming.Orbit)
        assert(scene.RenderMode == Enum.SceneRenderMode.Manual)

        scene.FieldOfView = 0
        assert(scene.FieldOfView == 1)
        scene.FramingPadding = 0.2
        assert(scene.FramingPadding == 1)

        scene:Redraw()
        scene:Redraw()

        local camera = Instance.new("Camera")
        camera.FieldOfView = 55
        scene.CurrentCamera = camera
        assert(scene.CurrentCamera == camera)
        assert(camera.FieldOfView == 55, "Camera keeps its own FieldOfView")
        local refused = pcall(function()
            scene.CurrentCamera = ball
        end)
        assert(not refused, "a part is not a camera")
        scene.CurrentCamera = nil
        assert(scene.CurrentCamera == nil)

        assert(not pcall(function() return Instance.new("Frame").Framing end))
        assert(not pcall(function() Instance.new("Frame"):Redraw() end))
        _G.scene = scene
        "#,
        "scene-frame",
    );

    let world = world.borrow();
    let arena = world.instances();
    let (id, scene) = arena
        .iter()
        .find(|node| node.class == ClassId::SceneFrame)
        .map(|node| match &node.component {
            InstanceComponent::GuiObject(gui) => (
                node.id,
                gui.scene
                    .as_deref()
                    .copied()
                    .expect("a SceneFrame has a scene"),
            ),
            _ => panic!("a SceneFrame is a GuiObject"),
        })
        .expect("the script made one");
    assert_eq!(scene.render_mode, SCENE_RENDER_MANUAL);
    assert_eq!(scene.framing, SCENE_FRAMING_ORBIT);
    assert_eq!(scene.redraw_request, 2, "two calls, two bumps");
    assert_eq!(scene.tint, [1.0, 0.5, 0.25]);
    assert_eq!(gui::scene_parts(arena, id).len(), 1);
    assert_eq!(world.seen().count(), 0);
}

#[test]
fn surface_gui_look_is_scriptable() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local part = Object.block()
        part.Parent = world
        local gui = Instance.new("SurfaceGui")
        gui.Parent = part
        assert(gui.LightInfluence == 0 and gui.Brightness == 1 and gui.AlwaysOnTop == false)
        gui.LightInfluence = 2
        gui.Brightness = 3
        gui.AlwaysOnTop = true
        assert(gui.LightInfluence == 1, "clamped to 1, got " .. gui.LightInfluence)
        assert(gui.Brightness == 3 and gui.AlwaysOnTop)
        gui.Brightness = -1
        assert(gui.Brightness == 0)
        local emitter = Instance.new("ParticleEmitter")
        emitter.LightInfluence = 0.5
        assert(emitter.LightInfluence == 0.5, "the emitters' own member still works")
        "#,
        "surface_gui_look",
    );
}

#[test]
fn surface_guis_size_canvas_by_metre() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local sign = Object.block()
            sign:RemoveComponent(RigidBody)
            sign:GetComponent(Geometry).Size = Vector3.new(2.24, 1.12, 0.28)
            sign.Parent = world
            local gui = Instance.new("SurfaceGui")
            gui.Name = "Sign"
            assert(gui.SizingMode == Enum.SurfaceGuiSizingMode.FixedSize)
            assert(math.abs(gui.PixelsPerMeter - 178.57) < 1e-3)
            gui.SizingMode = Enum.SurfaceGuiSizingMode.PixelsPerMeter
            gui.PixelsPerMeter = 64
            gui.Parent = sign
            assert(not pcall(function() gui.PixelsPerMeter = -1 end))
            assert(not pcall(function() return Instance.new("ScreenGui").SizingMode end))
        "#,
        "sizing",
    );
    let bytes = crate::serialize::save_astx(world.borrow().instances()).unwrap();
    let loaded = crate::serialize::load_astx(&bytes).unwrap();
    let layer = loaded
        .iter()
        .find(|node| node.name == "Sign")
        .and_then(|node| match &node.component {
            InstanceComponent::GuiLayer(layer) => Some(layer.clone()),
            _ => None,
        })
        .expect("saved");
    assert_eq!(
        layer.sizing_mode,
        crate::gui::SURFACE_SIZING_PIXELS_PER_METER
    );
    assert_eq!(layer.pixels_per_metre, 64.0);
    assert_eq!(layer.surface_canvas([8.0, 4.0]), [512.0, 256.0]);
}

#[test]
fn effect_component_shader_and_tweens() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local shader = Instance.new("GuiShader")
        assert(string.find(shader.Source, "fn shade"), "a new GuiShader starts from the template")
        shader.Source = "fn shade(input: EffectInput) -> vec4<f32> { return input.base * progress(); }"
        shader.Parent = game:GetService("Shared")
        assert(shader.CompileError == nil and shader.Compiled == false, "not compiled until drawn")

        local card = Instance.new("Frame")
        card.Name = "Card"
        local effect = card:AddComponent(Effect, {
            Shader = shader,
            Target = Enum.EffectTarget.Layer,
            Overflow = 12,
        })
        assert(effect.Shader == shader and effect.Target == Enum.EffectTarget.Layer)
        assert(effect.Duration == 1 and effect.Intensity == 1, "its defaults")
        assert(not pcall(function() effect.Shader = card end), "an Effect's Shader is a GuiShader")
        effect.Overflow = 9999
        assert(effect.Overflow == 512, `Overflow is held to 512, not {effect.Overflow}`)
        effect.Duration = 0
        game:GetService("Tweens"):Create(effect, TweenInfo.new(1, Enum.EasingStyle.Linear), { Progress = 1 }):Play()
        EffectHandle = effect
        "#,
        "effect-setup",
    );
    host.step(0.5);
    run_checked(
        &host,
        r#"
        local progress = EffectHandle.Progress
        assert(math.abs(progress - 0.5) < 0.01, `halfway through the tween, Progress is {progress}`)
        "#,
        "effect-tweened",
    );
    let world = world.borrow();
    let arena = world.instances();
    let card = arena
        .iter()
        .find(|node| node.name == "Card")
        .expect("the card");
    let effect = arena
        .gui_components(card.id)
        .and_then(|components| components.get(crate::gui::GuiLayoutKind::Effect))
        .expect("its Effect")
        .effect;
    let shader = arena
        .iter()
        .find(|node| node.class == ClassId::GuiShader)
        .expect("the shader");
    assert_eq!(effect.shader, Some(shader.id));
    assert_eq!(effect.target, crate::gui::EffectTarget::Layer);
    assert_eq!(effect.overflow, 512.0);
}
