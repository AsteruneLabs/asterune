use crate::input::InputEvent;
use crate::instance::InstanceId;
use crate::world::{EventLog, World};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuiInputKind {
    PointerEntered {
        x: i32,
        y: i32,
    },
    PointerExited {
        x: i32,
        y: i32,
    },
    PointerMoved {
        x: i32,
        y: i32,
    },
    Pressed {
        x: i32,
        y: i32,
    },
    Released {
        x: i32,
        y: i32,
    },
    Activated,
    LinkActivated {
        link: u16,
    },
    WheelForward {
        x: i32,
        y: i32,
    },
    WheelBackward {
        x: i32,
        y: i32,
    },
    Input(InputEvent),
    DragBegin {
        position: crate::world::UDim2,
    },
    DragStopped {
        x: i32,
        y: i32,
    },
    Focused,
    FocusLost {
        enter_pressed: bool,
        cancelled: bool,
    },
    ContextRequested {
        x: i32,
        y: i32,
    },
    Key(crate::gui::focus::KeyChord),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiInputEvent {
    pub target: InstanceId,
    pub kind: GuiInputKind,
}

impl World {
    pub fn record_gui_input(&mut self, target: InstanceId, kind: GuiInputKind) {
        let text_box = || {
            self.node(target)
                .is_some_and(|node| node.class == crate::instance::ClassId::TextBox)
        };
        match kind {
            GuiInputKind::Focused if text_box() => self.input_bindings.set_keyboard_captured(true),
            GuiInputKind::FocusLost { .. } if text_box() => {
                self.input_bindings.set_keyboard_captured(false)
            }
            _ => {}
        }
        self.gui_input.push(GuiInputEvent { target, kind });
        if let GuiInputKind::Input(event) = kind
            && event.is_secondary_press()
        {
            self.gui_input.push(GuiInputEvent {
                target,
                kind: GuiInputKind::ContextRequested {
                    x: event.position.x as i32,
                    y: event.position.y as i32,
                },
            });
        }
    }

    pub fn gui_input(&self) -> &EventLog<GuiInputEvent> {
        &self.gui_input
    }
}
