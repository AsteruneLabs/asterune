use asterune_game_core::WorldRef;
use asterune_game_core::gui::resolve_gui_layout;
use asterune_game_core::gui::{Flow, GuiLayoutKind};
use asterune_game_core::instance::InstanceArena;
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::{ScriptHost, World, place};
use glam::Vec3;

fn run_checked(host: &ScriptHost, source: &str, chunk: &str) {
    host.run(source, chunk).unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::scripting::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{chunk}: {errors:?}");
}

fn has_component(arena: &InstanceArena, kind: GuiLayoutKind) -> bool {
    arena.iter().any(|node| {
        arena
            .gui_components(node.id)
            .is_some_and(|held| held.has(kind))
    })
}

fn has_layout(arena: &InstanceArena, flow: Flow) -> bool {
    arena.iter().any(|node| {
        arena
            .gui_components(node.id)
            .and_then(|held| held.get(GuiLayoutKind::Layout))
            .is_some_and(|layout| layout.flow == flow)
    })
}

#[test]
fn gui_foundation_showcase_resolves() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(101, "GuiTester", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "GUI Foundation").unwrap();
    run_checked(
        &host,
        include_str!("../../../tests/places/gui-foundation-showcase.astra"),
        "gui-foundation-showcase",
    );

    let world = world.borrow();
    let player = world.data_model.player_instance(101).unwrap();
    let player_gui = world
        .instances()
        .find_first_child_of_class(player, ClassId::PlayerUI, false)
        .unwrap();
    let screen = world
        .instances()
        .find_first_child(player_gui, "FoundationGui", false)
        .unwrap();
    let layout = resolve_gui_layout(world.instances(), screen, (1280, 720), (0.0, 0.0, 0.0, 0.0));

    assert_eq!(layout.len(), 4);
    let panel = layout
        .iter()
        .find(|entry| entry.class == ClassId::Frame)
        .unwrap();
    assert_eq!(
        [panel.x, panel.y, panel.w, panel.h],
        [400.0, 240.0, 480.0, 240.0]
    );
    let button = layout
        .iter()
        .find(|entry| entry.class == ClassId::TextButton)
        .unwrap();
    assert_eq!(
        [button.x, button.y, button.w, button.h],
        [545.0, 404.0, 190.0, 48.0]
    );
    assert!(button.component.focus.focusable);
    assert_eq!(button.component.z_index, 3);
}

#[test]
fn gui_input_showcase_dispatches() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(102, "InputTester", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "GUI Input").unwrap();
    run_checked(
        &host,
        include_str!("../../../tests/places/gui-input-showcase.astra"),
        "gui-input-showcase",
    );

    let (button, status) = {
        let world = world.borrow();
        let arena = world.instances();
        (
            arena
                .iter()
                .find(|node| node.name == "InputButton")
                .unwrap()
                .id,
            arena.iter().find(|node| node.name == "Status").unwrap().id,
        )
    };
    host.fire_gui_pointer_signal(button, "PointerEntered", 640, 410);
    host.fire_gui_pointer_signal(button, "Pressed", 640, 410);
    host.fire_gui_signal(button, "Activated");

    let world = world.borrow();
    let status = world.node(status).unwrap();
    let InstanceComponent::GuiObject(status) = &status.component else {
        panic!("Status is not a GuiObject");
    };
    assert_eq!(status.text.as_ref().unwrap().text, "Clicked");
    let button = world.node(button).unwrap();
    let InstanceComponent::GuiObject(button) = &button.component else {
        panic!("InputButton is not a GuiObject");
    };
    assert_eq!(button.text.as_ref().unwrap().text, "INPUT ROUTED");
}

#[test]
fn core_ui_primitives() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(103, "CoreTester", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Core UI").unwrap();
    run_checked(
        &host,
        include_str!("../../../tests/places/core-ui-showcase.astra"),
        "core-ui-showcase",
    );

    let world = world.borrow();
    let arena = world.instances();
    let screen = arena
        .iter()
        .find(|node| node.name == "CoreUiPrimitives")
        .unwrap()
        .id;
    let layout = resolve_gui_layout(arena, screen, (1280, 720), (0.0, 0.0, 0.0, 0.0));
    let line = layout
        .iter()
        .find(|entry| arena.get(entry.instance_id).unwrap().name == "ScrolledLine")
        .unwrap();
    assert_eq!([line.x, line.y], [38.0, 120.0]);
    let input = arena.iter().find(|node| node.name == "ChatInput").unwrap();
    let InstanceComponent::GuiObject(input) = &input.component else {
        panic!()
    };
    assert_eq!(input.text.as_ref().unwrap().text, "Type here");
    assert!(!input.text_box.as_ref().unwrap().clear_text_on_focus);
    let saved = place::save_place(arena).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let loaded_scroll = loaded
        .iter()
        .find(|node| node.class == ClassId::ScrollingFrame)
        .unwrap();
    let InstanceComponent::GuiObject(loaded_scroll) = &loaded_scroll.component else {
        panic!()
    };
    assert_eq!(
        loaded_scroll.scrolling.as_ref().unwrap().canvas_position,
        [0.0, 40.0]
    );
    assert!(loaded.iter().any(|node| node.class == ClassId::TextBox));
}

#[test]
fn gui_images_layers_layouts_scriptable() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(104, "GuiProbe", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Complete GUI").unwrap();
    run_checked(
        &host,
        r#"
        local Players = game:GetService("Players")
        local player = Players:GetPlayers()[1]
        local screen = Instance.new("ScreenGui", player.UI)
        screen.Name = "CompleteGui"

        local listFrame = Instance.new("Frame", screen)
        listFrame.Name = "ListFrame"
        listFrame.Position = UDim2.new(0, 20, 0, 30)
        listFrame.Size = UDim2.new(0, 220, 0, 180)

        local padding = listFrame:AddComponent(Padding)
        padding.Left = UDim.new(0, 10)
        padding.Top = UDim.new(0, 12)

        local list = listFrame:AddComponent(Layout, { Flow = Enum.Flow.Column })
        list.Flow = Enum.Flow.Column
        list.Gap = UDim.new(0, 6)

        local image = Instance.new("ImageLabel", listFrame)
        image.Name = "Icon"
        image.Size = UDim2.new(0, 64, 0, 32)
        image.Image = "asterune://logo"
        image.ImageColor = Color.new(0.25, 0.75, 1)
        image.ImageTransparency = 0.2
        image.ImageRectOffset = Vector2.new(8, 16)
        image.ImageRectSize = Vector2.new(128, 64)
        image.ScaleType = Enum.ScaleType.Slice
        image.SliceCenter = {4, 5, 60, 61}

        local button = Instance.new("ImageButton", listFrame)
        button.Name = "IconButton"
        button.Size = UDim2.new(0, 80, 0, 40)
        button.Image = "asterune://logo"
        button.Draggable = true

        local label = Instance.new("TextLabel", listFrame)
        label.Name = "Stroked"
        label.Size = UDim2.new(0, 120, 0, 24)
        label.Text = "Stroke"
        label.TextStrokeColor = Color.new(1, 0, 0)
        label.TextStrokeTransparency = 0.25

        local part = Object.block({ Parent = game.World })
        part.Name = "GuiAdornee"

        local billboard = Instance.new("BillboardGui", part)
        billboard.Name = "NameBillboard"
        billboard.Adornee = part
        billboard.Size = UDim2.new(0, 180, 0, 48)
        billboard.ViewOffset = Vector3.new(0, 4, 0)
        billboard.AlwaysOnTop = true

        local surface = Instance.new("SurfaceGui", part)
        surface.Name = "FaceGui"
        surface.Adornee = part
        surface.CanvasSize = Vector2.new(512, 256)
        surface.Face = Enum.NormalId.Top
        surface.Active = true

        local gridFrame = Instance.new("Frame", screen)
        gridFrame.Name = "GridFrame"
        gridFrame.Position = UDim2.new(0, 300, 0, 30)
        gridFrame.Size = UDim2.new(0, 220, 0, 180)
        local grid = gridFrame:AddComponent(Layout, { Flow = Enum.Flow.Grid })
        grid.CellSize = UDim2.new(0, 50, 0, 30)
        grid.CellPadding = UDim2.new(0, 5, 0, 7)
        for index = 1, 3 do
            local cell = Instance.new("Frame", gridFrame)
            cell.Name = "GridCell" .. index
        end

        local pageFrame = Instance.new("Frame", screen)
        pageFrame.Name = "PageFrame"
        pageFrame.Position = UDim2.new(0, 20, 0, 250)
        pageFrame.Size = UDim2.new(0, 100, 0, 40)
        local pager = pageFrame:AddComponent(Layout, { Flow = Enum.Flow.Pages })
        pager.Page = 1
        local pageA = Instance.new("Frame", pageFrame)
        pageA.Name = "PageA"
        local pageB = Instance.new("Frame", pageFrame)
        pageB.Name = "PageB"

        local scaleFrame = Instance.new("Frame", screen)
        scaleFrame.Name = "ScaleFrame"
        scaleFrame.Position = UDim2.new(0, 300, 0, 250)
        scaleFrame.Size = UDim2.new(0, 120, 0, 80)
        local scaler = scaleFrame:AddComponent(Scale)
        scaler.Value = 2
        local constraint = scaleFrame:AddComponent(SizeLimit)
        constraint.MinSize = Vector2.new(30, 30)
        constraint.MaxSize = Vector2.new(40, 40)
        local scaled = Instance.new("Frame", scaleFrame)
        scaled.Name = "ScaledChild"
        scaled.Size = UDim2.new(0, 10, 0, 10)
        "#,
        "complete-gui",
    );

    let world = world.borrow();
    let arena = world.instances();
    let screen = arena
        .iter()
        .find(|node| node.name == "CompleteGui")
        .unwrap()
        .id;
    let layout = resolve_gui_layout(arena, screen, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let icon = layout
        .iter()
        .find(|entry| arena.get(entry.instance_id).unwrap().name == "Icon")
        .unwrap();
    assert_eq!([icon.x, icon.y, icon.w, icon.h], [30.0, 42.0, 64.0, 32.0]);
    let icon_button = layout
        .iter()
        .find(|entry| arena.get(entry.instance_id).unwrap().name == "IconButton")
        .unwrap();
    assert_eq!([icon_button.x, icon_button.y], [30.0, 80.0]);
    assert!(icon_button.component.draggable);
    assert_eq!(icon.component.image.as_ref().unwrap().scale_type, 1);
    assert_eq!(
        icon.component.image.as_ref().unwrap().slice_center,
        [4.0, 5.0, 60.0, 61.0]
    );

    let grid3 = layout
        .iter()
        .find(|entry| arena.get(entry.instance_id).unwrap().name == "GridCell3")
        .unwrap();
    assert_eq!(
        [grid3.x, grid3.y, grid3.w, grid3.h],
        [410.0, 30.0, 50.0, 30.0]
    );
    let page_a = layout
        .iter()
        .find(|entry| arena.get(entry.instance_id).unwrap().name == "PageA")
        .unwrap();
    let page_b = layout
        .iter()
        .find(|entry| arena.get(entry.instance_id).unwrap().name == "PageB")
        .unwrap();
    assert_eq!([page_a.x, page_b.x], [-80.0, 20.0]);
    let scaled = layout
        .iter()
        .find(|entry| arena.get(entry.instance_id).unwrap().name == "ScaledChild")
        .unwrap();
    assert_eq!([scaled.w, scaled.h], [20.0, 20.0]);
    let scale_frame = layout
        .iter()
        .find(|entry| arena.get(entry.instance_id).unwrap().name == "ScaleFrame")
        .unwrap();
    assert_eq!(
        [scale_frame.w, scale_frame.h],
        [80.0, 80.0],
        "size limits apply first (40×40), then Scale scales the element it is on"
    );

    let billboard = arena
        .iter()
        .find(|node| node.class == ClassId::BillboardGui)
        .unwrap();
    let InstanceComponent::GuiLayer(billboard) = &billboard.component else {
        panic!("BillboardGui did not store layer state")
    };
    assert!(billboard.always_on_top);
    assert_eq!(billboard.view_offset, [0.0, 4.0, 0.0]);

    let surface = arena
        .iter()
        .find(|node| node.class == ClassId::SurfaceGui)
        .unwrap();
    let InstanceComponent::GuiLayer(surface) = &surface.component else {
        panic!("SurfaceGui did not store layer state")
    };
    assert_eq!(surface.canvas_size, [512.0, 256.0]);
    assert_eq!(surface.face, 1);

    let saved = place::save_place(arena).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    assert!(loaded.iter().any(|node| node.class == ClassId::ImageLabel));
    assert!(loaded.iter().any(|node| node.class == ClassId::ImageButton));
    assert!(
        loaded
            .iter()
            .any(|node| node.class == ClassId::BillboardGui)
    );
    assert!(loaded.iter().any(|node| node.class == ClassId::SurfaceGui));
    for flow in [Flow::Column, Flow::Grid, Flow::Pages] {
        assert!(
            has_layout(&loaded, flow),
            "a {flow:?} layout survives a save"
        );
    }
    for kind in [GuiLayoutKind::Scale, GuiLayoutKind::SizeConstraint] {
        assert!(
            has_component(&loaded, kind),
            "a {kind:?} component survives a save"
        );
    }
}

#[test]
fn dialog_showcase_resolves() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(103, "DialogTester", Vec3::ZERO);
    world
        .borrow_mut()
        .data_model
        .on_player_join(103, "DialogTester");

    let host = ScriptHost::new(world.clone(), "Dialog Showcase").unwrap();
    run_checked(
        &host,
        include_str!("../../../tests/places/dialog-showcase.astra"),
        "dialog-showcase",
    );

    for _ in 0..120 {
        host.step(1.0 / 60.0);
    }

    {
        let w = world.borrow();
        let player = w.data_model.player_instance(103).unwrap();
        let player_gui = w
            .instances()
            .find_first_child_of_class(player, ClassId::PlayerUI, false)
            .unwrap();
        let initial = w.instances().children(player_gui);
        assert!(
            initial.is_empty(),
            "no dialogs before touch, got {initial:?}"
        );
    }

    let ped1 = {
        let w = world.borrow();
        w.instances()
            .find_first_child(w.world_root_id(), "DialogPedestal1", false)
            .unwrap()
    };
    let body = world.borrow().controlled_by(103).unwrap();
    host.fire_touched(ped1, body);

    for _ in 0..130 {
        host.step(1.0 / 60.0);
    }

    let screen = {
        let w = world.borrow();
        let player = w.data_model.player_instance(103).unwrap();
        let player_gui = w
            .instances()
            .find_first_child_of_class(player, ClassId::PlayerUI, false)
            .unwrap();
        let children = w.instances().children(player_gui);
        assert!(
            !children.is_empty(),
            "dialog ScreenGuis should exist after touch"
        );

        w.instances()
            .find_first_child(player_gui, "Dialog_prompt", false)
            .unwrap()
    };

    let layout = {
        let w = world.borrow();
        resolve_gui_layout(w.instances(), screen, (1280, 720), (0.0, 0.0, 0.0, 0.0))
    };
    assert!(
        layout.len() >= 6,
        "dialog layout entry count {}",
        layout.len()
    );

    let panel = layout
        .iter()
        .find(|entry| entry.class == ClassId::Frame && entry.z_index == 11)
        .expect("dialog panel frame found");
    assert!(
        (panel.x - 440.0).abs() < 1.0
            && (panel.y - 230.0).abs() < 1.0
            && (panel.w - 400.0).abs() < 1.0
            && (panel.h - 260.0).abs() < 1.0,
        "centered panel got ({}, {}, {}, {})",
        panel.x,
        panel.y,
        panel.w,
        panel.h
    );

    let btn = layout
        .iter()
        .find(|entry| entry.class == ClassId::TextButton && entry.component.focus.focusable)
        .expect("OK button found");
    assert!(
        (btn.w - 106.0).abs() < 1.0 && (btn.h - 36.0).abs() < 1.0,
        "OK button size got ({}, {})",
        btn.w,
        btn.h
    );
    assert_eq!(btn.z_index, 12, "OK button z-index");

    let ped2 = {
        let w = world.borrow();
        w.instances()
            .find_first_child(w.world_root_id(), "DialogPedestal2", false)
            .unwrap()
    };
    host.fire_touched(ped2, body);
    for _ in 0..130 {
        host.step(1.0 / 60.0);
    }
    {
        let w = world.borrow();
        let player = w.data_model.player_instance(103).unwrap();
        let player_gui = w
            .instances()
            .find_first_child_of_class(player, ClassId::PlayerUI, false)
            .unwrap();
        assert!(
            w.instances()
                .find_first_child(player_gui, "Dialog_confirm", false)
                .is_some(),
            "confirm dialog built"
        );
    }

    let ped4 = {
        let w = world.borrow();
        w.instances()
            .find_first_child(w.world_root_id(), "DialogPedestal4", false)
            .unwrap()
    };
    host.fire_touched(ped4, body);
    for _ in 0..130 {
        host.step(1.0 / 60.0);
    }
    {
        let w = world.borrow();
        let player = w.data_model.player_instance(103).unwrap();
        let player_gui = w
            .instances()
            .find_first_child_of_class(player, ClassId::PlayerUI, false)
            .unwrap();
        assert!(
            w.instances()
                .find_first_child(player_gui, "Dialog_multipl", false)
                .is_some(),
            "multi-step dialog built"
        );
    }
}

#[test]
#[cfg(feature = "ui")]
fn caret_steps_by_grapheme() {
    use asterune_game_core::gui::{Caret, TextEdit, apply_text_edit};

    let accented = "e\u{301}x";
    let mut text = accented.to_owned();
    let caret = Caret {
        position: text.len(),
        anchor: None,
    };
    let caret = apply_text_edit(
        &mut text,
        caret,
        TextEdit::Left {
            word: false,
            extend: false,
        },
        "",
    );
    assert_eq!(caret.position, "e\u{301}".len());
    let caret = apply_text_edit(
        &mut text,
        caret,
        TextEdit::Left {
            word: false,
            extend: false,
        },
        "",
    );
    assert_eq!(
        caret.position, 0,
        "one press crosses the letter and its accent"
    );
    let caret = apply_text_edit(
        &mut text,
        caret,
        TextEdit::Right {
            word: false,
            extend: false,
        },
        "",
    );
    assert_eq!(caret.position, "e\u{301}".len());
    let caret = apply_text_edit(&mut text, caret, TextEdit::Backspace { word: false }, "");
    assert_eq!(
        (text.as_str(), caret.position),
        ("x", 0),
        "backspace takes the whole grapheme"
    );

    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    let mut text = format!("{family}!");
    let caret = Caret {
        position: 0,
        anchor: None,
    };
    let caret = apply_text_edit(&mut text, caret, TextEdit::Delete { word: false }, "");
    assert_eq!(
        (text.as_str(), caret.position),
        ("!", 0),
        "delete takes the whole family"
    );
}
