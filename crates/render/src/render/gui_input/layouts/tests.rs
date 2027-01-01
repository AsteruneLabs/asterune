use asterune_runtime::gui::{GuiClipRect, GuiLayerComponent, GuiObjectComponent, GuiObjectKind};
use asterune_runtime::instance::{ClassId, InstanceArena, InstanceComponent};
use asterune_runtime::reflection::UDimValue;

use super::*;
use crate::render::gui_input::state::{GuiInputState, GuiPointerEvent, GuiSignal, hit_test};

fn rect(id: InstanceId, z_index: i32) -> GuiLayoutRect {
    let mut component = GuiObjectComponent::new(GuiObjectKind::TextButton);
    component.z_index = z_index;
    GuiLayoutRect {
        instance_id: id,
        class: ClassId::TextButton,
        x: 10.0,
        y: 20.0,
        w: 100.0,
        h: 50.0,
        z_index,
        rotation_degrees: 0.0,
        clips_descendants: false,
        visible: true,
        clip: asterune_runtime::gui::GuiClip::default(),
        opacity: 1.0,
        component,
        padding: [0.0; 4],
        transform: None,
    }
}

#[test]
fn hit_test_uses_draw_order() {
    let layouts = vec![rect(1, 1), rect(2, 2), rect(3, 2)];
    assert_eq!(hit_test(&layouts, (20.0, 30.0)).unwrap().instance_id, 3);
}

#[test]
fn later_screen_gui_above_earlier() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let mut buttons = Vec::new();
    for (name, z_index) in [("Earlier", 10), ("Later", 1)] {
        let screen = arena.allocate(
            ClassId::ScreenGui,
            name,
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(player_gui)).unwrap();
        let mut button = GuiObjectComponent::new(GuiObjectKind::TextButton);
        button.size = [
            UDimValue {
                scale: 0.0,
                offset: 100,
            },
            UDimValue {
                scale: 0.0,
                offset: 100,
            },
        ];
        button.z_index = z_index;
        let button = arena.allocate(
            ClassId::TextButton,
            name,
            InstanceComponent::GuiObject(button),
        );
        arena.set_parent(button, Some(screen)).unwrap();
        buttons.push(button);
    }
    let layouts = collect_gui_layouts(&arena, (200, 200), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(
        hit_test(&layouts, (10.0, 10.0)).unwrap().instance_id,
        buttons[1]
    );
    let earlier = arena.get(buttons[0]).unwrap().parent.unwrap();
    if let InstanceComponent::GuiLayer(layer) = &mut arena.get_mut(earlier).unwrap().component {
        layer.display_order = 100;
    }
    let layouts = collect_gui_layouts(&arena, (200, 200), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(
        hit_test(&layouts, (10.0, 10.0)).unwrap().instance_id,
        buttons[0],
        "DisplayOrder overrides creation order for both drawing and input"
    );
}

#[test]
fn hit_test_respects_active_visible_clip() {
    let mut inactive = rect(1, 3);
    inactive.component.active = false;
    let mut clipped = rect(2, 2);
    clipped.clip.rect = Some(GuiClipRect {
        x: 50.0,
        y: 20.0,
        w: 60.0,
        h: 50.0,
    });
    let hidden = GuiLayoutRect {
        visible: false,
        ..rect(3, 4)
    };
    let layouts = vec![clipped, inactive, hidden];
    assert_eq!(hit_test(&layouts, (25.0, 30.0)).unwrap().instance_id, 1);
    assert!(hit_test_active(&layouts, (25.0, 30.0)).is_none());
    assert_eq!(
        hit_test_active(&layouts, (60.0, 30.0)).unwrap().instance_id,
        2
    );
}

#[test]
fn non_catching_element_passes_pointer() {
    let row = rect(1, 1);
    let mut glyph = rect(2, 2);
    glyph.component.catches_pointer = false;
    let layouts = vec![row, glyph];
    assert_eq!(
        hit_test(&layouts, (25.0, 30.0)).unwrap().instance_id,
        1,
        "hover should fall through to the row"
    );
    assert_eq!(
        hit_test_active(&layouts, (25.0, 30.0)).unwrap().instance_id,
        1,
        "and so should a click"
    );
}

#[test]
fn rotated_hit_test() {
    let rotated = GuiLayoutRect {
        w: 100.0,
        h: 20.0,
        rotation_degrees: 90.0,
        ..rect(1, 1)
    };
    assert!(hit_test(std::slice::from_ref(&rotated), (60.0, 75.0)).is_some());
    assert!(hit_test(&[rotated], (20.0, 30.0)).is_none());
}

#[test]
fn skewed_hit_test_follows_shear() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let px = |offset| UDimValue { scale: 0.0, offset };
    let mut button = GuiObjectComponent::new(GuiObjectKind::TextButton);
    button.position = [px(100), px(100)];
    button.size = [px(100), px(40)];
    button.skew = [1.0, 0.0];
    let button_id = arena.allocate(
        ClassId::TextButton,
        "Button",
        InstanceComponent::GuiObject(button),
    );
    arena.set_parent(button_id, Some(screen)).unwrap();
    let mut child = GuiObjectComponent::new(GuiObjectKind::TextButton);
    child.size = [px(10), px(40)];
    let child_id = arena.allocate(
        ClassId::TextButton,
        "Child",
        InstanceComponent::GuiObject(child),
    );
    arena.set_parent(child_id, Some(button_id)).unwrap();
    let layouts = collect_gui_layouts(&arena, (400, 300), (0.0, 0.0, 0.0, 0.0));
    let at = |point| hit_test(&layouts, point).map(|rect| rect.instance_id);

    assert_eq!(
        at((205.0, 102.0)),
        Some(button_id),
        "right of its laid-out top right"
    );
    assert_eq!(at((195.0, 138.0)), None, "inside its laid-out bottom right");
    assert_eq!(
        at((92.0, 138.0)),
        Some(child_id),
        "the child, sheared left at the bottom"
    );
    assert_eq!(
        at((105.0, 138.0)),
        Some(button_id),
        "past the child's sheared box"
    );
}

#[test]
fn rotated_child_hit_clipped_by_ancestor() {
    use asterune_runtime::gui::{GuiClip, GuiClipMask};
    let clip = GuiClipRect {
        x: 10.0,
        y: 20.0,
        w: 100.0,
        h: 50.0,
    };
    let mut rotated = GuiLayoutRect {
        x: 60.0,
        y: 40.0,
        w: 100.0,
        h: 20.0,
        rotation_degrees: 90.0,
        ..rect(1, 1)
    };
    rotated.clip.rect = Some(clip);
    assert!(
        hit_test(std::slice::from_ref(&rotated), (105.0, 60.0)).is_some(),
        "inside both"
    );
    assert!(
        hit_test(std::slice::from_ref(&rotated), (105.0, 90.0)).is_none(),
        "on the child, below the clip"
    );
    assert!(
        hit_test(std::slice::from_ref(&rotated), (115.0, 30.0)).is_none(),
        "on the child, right of the clip"
    );

    let mut upright = rect(2, 1);
    upright.clip = GuiClip {
        rect: Some(GuiClipRect {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 50.0,
        }),
        mask: Some(GuiClipMask {
            rect: GuiClipRect {
                x: 10.0,
                y: 20.0,
                w: 100.0,
                h: 50.0,
            },
            radii: [20.0; 4],
            rotation: None,
            transform: None,
        }),
    };
    assert!(
        hit_test(std::slice::from_ref(&upright), (12.0, 22.0)).is_none(),
        "the cut corner"
    );
    assert!(
        hit_test(std::slice::from_ref(&upright), (30.0, 22.0)).is_some(),
        "the flat edge"
    );

    let mut under_turned = rect(3, 1);
    under_turned.x = 0.0;
    under_turned.y = 0.0;
    under_turned.w = 300.0;
    under_turned.h = 300.0;
    under_turned.clip = GuiClip {
        rect: None,
        mask: Some(GuiClipMask {
            rect: GuiClipRect {
                x: 60.0,
                y: 40.0,
                w: 100.0,
                h: 20.0,
            },
            radii: [0.0; 4],
            rotation: Some((90.0, [110.0, 50.0])),
            transform: None,
        }),
    };
    assert!(hit_test(std::slice::from_ref(&under_turned), (105.0, 90.0)).is_some());
    assert!(
        hit_test(std::slice::from_ref(&under_turned), (70.0, 50.0)).is_none(),
        "where the bar was before it turned"
    );
}

#[test]
fn world_layers_hit_below_screens() {
    let world_button = rect(1, 1);
    let mut screen_button = rect(2, 1);
    screen_button.x = 60.0;
    let mut state = GuiInputState::default();
    state.process_layered(
        &[
            std::slice::from_ref(&world_button),
            std::slice::from_ref(&screen_button),
        ],
        GuiPointerEvent::Moved((20.0, 30.0)),
    );
    assert_eq!(
        state.active_hovered(),
        Some(1),
        "only the world button is here"
    );
    let down = state.process_layered(
        &[
            std::slice::from_ref(&world_button),
            std::slice::from_ref(&screen_button),
        ],
        GuiPointerEvent::Button1Pressed,
    );
    assert!(down.signals.contains(&GuiSignal::MouseButton1Down {
        target: 1,
        x: 20,
        y: 30
    }));
    state.process_layered(
        &[
            std::slice::from_ref(&world_button),
            std::slice::from_ref(&screen_button),
        ],
        GuiPointerEvent::Button1Released,
    );
    state.process_layered(
        &[
            std::slice::from_ref(&world_button),
            std::slice::from_ref(&screen_button),
        ],
        GuiPointerEvent::Moved((80.0, 30.0)),
    );
    assert_eq!(
        state.active_hovered(),
        Some(2),
        "both are here; the screen's is on top"
    );
}

#[test]
fn pointer_state_signals() {
    let layouts = vec![rect(7, 1)];
    let mut state = GuiInputState::default();
    let moved = state.process(&layouts, GuiPointerEvent::Moved((25.8, 35.9)));
    assert!(moved.sunk);
    assert_eq!(
        moved.signals,
        vec![
            GuiSignal::MouseEnter {
                target: 7,
                x: 25,
                y: 35
            },
            GuiSignal::MouseMoved {
                target: 7,
                x: 25,
                y: 35
            },
            GuiSignal::InputChanged {
                target: 7,
                x: 25,
                y: 35,
                dx: 0,
                dy: 0
            }
        ]
    );

    let down = state.process(&layouts, GuiPointerEvent::Button1Pressed);
    assert_eq!(state.pressed(), Some(7));
    assert_eq!(
        down.signals,
        vec![
            GuiSignal::InputBegan {
                target: 7,
                x: 25,
                y: 35
            },
            GuiSignal::MouseButton1Down {
                target: 7,
                x: 25,
                y: 35
            }
        ]
    );

    let up = state.process(&layouts, GuiPointerEvent::Button1Released);
    assert!(up.sunk);
    assert_eq!(
        up.signals,
        vec![
            GuiSignal::InputEnded {
                target: 7,
                x: 25,
                y: 35
            },
            GuiSignal::MouseButton1Up {
                target: 7,
                x: 25,
                y: 35
            },
            GuiSignal::MouseButton1Click { target: 7 },
        ]
    );

    let left = state.process(&layouts, GuiPointerEvent::LeftViewport);
    assert_eq!(
        left.signals,
        vec![GuiSignal::MouseLeave {
            target: 7,
            x: 25,
            y: 35
        }]
    );
}

#[test]
fn draggable_gui_fires_drag_lifecycle() {
    let mut layout = rect(8, 1);
    layout.component.draggable = true;
    let layouts = vec![layout];
    let mut state = GuiInputState::default();
    state.process(&layouts, GuiPointerEvent::Moved((30.0, 40.0)));

    let down = state.process(&layouts, GuiPointerEvent::Button1Pressed);
    assert_eq!(
        down.signals,
        vec![
            GuiSignal::InputBegan {
                target: 8,
                x: 30,
                y: 40
            },
            GuiSignal::MouseButton1Down {
                target: 8,
                x: 30,
                y: 40
            },
            GuiSignal::DragBegin { target: 8 },
        ]
    );

    let moved = state.process(&layouts, GuiPointerEvent::Moved((35.0, 45.0)));
    assert!(moved.signals.contains(&GuiSignal::DragMoved {
        target: 8,
        dx: 5,
        dy: 5,
    }));

    let up = state.process(&layouts, GuiPointerEvent::Button1Released);
    assert_eq!(
        up.signals,
        vec![
            GuiSignal::InputEnded {
                target: 8,
                x: 35,
                y: 45
            },
            GuiSignal::MouseButton1Up {
                target: 8,
                x: 35,
                y: 45
            },
            GuiSignal::DragStopped {
                target: 8,
                x: 35,
                y: 45
            },
            GuiSignal::MouseButton1Click { target: 8 },
        ]
    );
}

#[test]
fn pressed_control_captures_pointer() {
    let track = rect(9, 1);
    let mut state = GuiInputState::default();
    state.process(
        std::slice::from_ref(&track),
        GuiPointerEvent::Moved((25.0, 30.0)),
    );
    state.process(
        std::slice::from_ref(&track),
        GuiPointerEvent::Button1Pressed,
    );

    let away = state.process(
        std::slice::from_ref(&track),
        GuiPointerEvent::Moved((400.0, 300.0)),
    );
    assert!(
        away.signals
            .iter()
            .any(|signal| matches!(signal, GuiSignal::InputChanged { target: 9, .. })),
        "the held control should still be told where the pointer went: {:?}",
        away.signals
    );
    assert!(
        away.sunk,
        "and the game must not also receive the movement, or a drag turns the camera"
    );

    let up = state.process(
        std::slice::from_ref(&track),
        GuiPointerEvent::Button1Released,
    );
    assert!(
        up.signals
            .iter()
            .any(|signal| matches!(signal, GuiSignal::MouseButton1Up { target: 9, .. }))
    );
    let after = state.process(&[track], GuiPointerEvent::Moved((420.0, 320.0)));
    assert!(
        !after
            .signals
            .iter()
            .any(|signal| matches!(signal, GuiSignal::InputChanged { target: 9, .. })),
        "and nothing follows once it is released"
    );
}

#[test]
fn press_targets_any_active_element() {
    for (class, kind) in [
        (ClassId::TextBox, GuiObjectKind::TextBox),
        (ClassId::ScrollingFrame, GuiObjectKind::ScrollingFrame),
    ] {
        let mut target = rect(11, 1);
        target.class = class;
        target.component = GuiObjectComponent::new(kind);
        assert!(
            target.component.active && target.component.button.is_none(),
            "{kind:?} is Active without being a button, which is the case at issue"
        );

        let mut state = GuiInputState::default();
        state.process(
            std::slice::from_ref(&target),
            GuiPointerEvent::Moved((20.0, 30.0)),
        );
        let down = state.process(
            std::slice::from_ref(&target),
            GuiPointerEvent::Button1Pressed,
        );
        assert!(down.sunk, "{kind:?} is Active, so the press stops here");
        assert_eq!(state.pressed(), Some(11));
        let up = state.process(&[target], GuiPointerEvent::Button1Released);
        assert!(
            up.signals
                .contains(&GuiSignal::MouseButton1Click { target: 11 }),
            "{kind:?} should complete a click: {:?}",
            up.signals
        );
    }
}

#[test]
fn inactive_frame_hover_only() {
    let mut frame = rect(5, 1);
    frame.class = ClassId::Frame;
    frame.component.kind = GuiObjectKind::Frame;
    frame.component.active = false;
    frame.component.button = None;
    let mut state = GuiInputState::default();
    let moved = state.process(
        std::slice::from_ref(&frame),
        GuiPointerEvent::Moved((20.0, 30.0)),
    );
    assert!(!moved.sunk);
    assert_eq!(
        moved.signals,
        vec![
            GuiSignal::MouseEnter {
                target: 5,
                x: 20,
                y: 30
            },
            GuiSignal::MouseMoved {
                target: 5,
                x: 20,
                y: 30
            },
            GuiSignal::InputChanged {
                target: 5,
                x: 20,
                y: 30,
                dx: 0,
                dy: 0
            }
        ]
    );
    let pressed = state.process(&[frame], GuiPointerEvent::Button1Pressed);
    assert!(!pressed.sunk);
    assert_eq!(
        pressed.signals,
        vec![GuiSignal::InputBegan {
            target: 5,
            x: 20,
            y: 30
        }]
    );
    assert_eq!(state.pressed(), None);
}

#[test]
fn right_mouse_dispatches_input() {
    let layouts = vec![rect(12, 1)];
    let mut state = GuiInputState::default();
    state.process(&layouts, GuiPointerEvent::Moved((20.0, 30.0)));
    let down = state.process(&layouts, GuiPointerEvent::Button2Pressed);
    assert_eq!(
        down.signals,
        vec![GuiSignal::InputBeganRight {
            target: 12,
            x: 20,
            y: 30,
        }]
    );
    let up = state.process(&layouts, GuiPointerEvent::Button2Released);
    assert_eq!(
        up.signals,
        vec![GuiSignal::InputEndedRight {
            target: 12,
            x: 20,
            y: 30,
        }]
    );
}

#[test]
fn release_outside_skips_click() {
    let layouts = vec![rect(9, 1)];
    let mut state = GuiInputState::default();
    state.process(&layouts, GuiPointerEvent::Moved((20.0, 30.0)));
    state.process(&layouts, GuiPointerEvent::Button1Pressed);
    let moved = state.process(&layouts, GuiPointerEvent::Moved((200.0, 200.0)));
    assert_eq!(
        moved.signals,
        vec![
            GuiSignal::MouseLeave {
                target: 9,
                x: 200,
                y: 200
            },
            GuiSignal::MouseMoved {
                target: 9,
                x: 200,
                y: 200
            },
            GuiSignal::InputChanged {
                target: 9,
                x: 200,
                y: 200,
                dx: 180,
                dy: 170
            },
        ]
    );
    let up = state.process(&layouts, GuiPointerEvent::Button1Released);
    assert_eq!(
        up.signals,
        vec![
            GuiSignal::InputEnded {
                target: 9,
                x: 200,
                y: 200
            },
            GuiSignal::MouseButton1Up {
                target: 9,
                x: 200,
                y: 200
            }
        ]
    );
}
