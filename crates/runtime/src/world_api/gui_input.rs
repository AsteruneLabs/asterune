use super::{GuiRef, InputObject, TextBoxRef, WorldError};
use crate::instance::{ClassId, InstanceId};
use crate::world::World;
use crate::world::gui_input::{GuiInputEvent, GuiInputKind};

pub struct GuiButtonRef<'w>(#[allow(dead_code)] GuiRef<'w>);

impl<'w> GuiButtonRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id).map(|node| node.class) {
            Some(ClassId::TextButton | ClassId::ImageButton) => GuiRef::of(world, id).map(Self),
            Some(class) => Err(WorldError::WrongClass {
                expected: "GuiButton",
                found: class.name(),
                id,
            }),
            None => Err(WorldError::Gone {
                class: "GuiButton",
                id,
            }),
        }
    }
}

fn input(event: &GuiInputEvent, state: u32) -> Option<(InputObject,)> {
    match event.kind {
        GuiInputKind::Input(input) if input.state == state => Some((InputObject::of(input),)),
        _ => None,
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.input", read = GuiRef)]
impl GuiRef<'_> {
    /// The pointer came over it, at (x, y) pixels.
    #[api(event = "PointerEntered", args = "x, y", arg_types = "number, number", reflect = event("PointerEntered"))]
    pub fn pointer_entered(event: &GuiInputEvent) -> Option<(i32, i32)> {
        match event.kind {
            GuiInputKind::PointerEntered { x, y } => Some((x, y)),
            _ => None,
        }
    }

    /// The pointer left it.
    #[api(event = "PointerExited", args = "x, y", arg_types = "number, number", reflect = event("PointerExited"))]
    pub fn pointer_exited(event: &GuiInputEvent) -> Option<(i32, i32)> {
        match event.kind {
            GuiInputKind::PointerExited { x, y } => Some((x, y)),
            _ => None,
        }
    }

    /// The pointer moved over it.
    #[api(event = "PointerMoved", args = "x, y", arg_types = "number, number", reflect = event("PointerMoved"))]
    pub fn pointer_moved(event: &GuiInputEvent) -> Option<(i32, i32)> {
        match event.kind {
            GuiInputKind::PointerMoved { x, y } => Some((x, y)),
            _ => None,
        }
    }

    /// The wheel turned forward over it.
    #[api(event = "MouseWheelForward", args = "x, y", arg_types = "number, number", reflect = event("MouseWheelForward"))]
    pub fn mouse_wheel_forward(event: &GuiInputEvent) -> Option<(i32, i32)> {
        match event.kind {
            GuiInputKind::WheelForward { x, y } => Some((x, y)),
            _ => None,
        }
    }

    /// The wheel turned back over it.
    #[api(event = "MouseWheelBackward", args = "x, y", arg_types = "number, number", reflect = event("MouseWheelBackward"))]
    pub fn mouse_wheel_backward(event: &GuiInputEvent) -> Option<(i32, i32)> {
        match event.kind {
            GuiInputKind::WheelBackward { x, y } => Some((x, y)),
            _ => None,
        }
    }

    /// A drag of it began, from where it was.
    #[api(event = "DragBegin", args = "initialPosition", arg_types = "UDim2", reflect = deprecated_event("DragBegin"))]
    pub fn drag_begin(event: &GuiInputEvent) -> Option<(crate::world::UDim2,)> {
        match event.kind {
            GuiInputKind::DragBegin { position } => Some((position,)),
            _ => None,
        }
    }

    /// A drag of it stopped, at (x, y) pixels.
    #[api(event = "DragStopped", args = "x, y", arg_types = "number, number", reflect = deprecated_event("DragStopped"))]
    pub fn drag_stopped(event: &GuiInputEvent) -> Option<(i32, i32)> {
        match event.kind {
            GuiInputKind::DragStopped { x, y } => Some((x, y)),
            _ => None,
        }
    }

    /// Input began over it.
    #[api(event = "InputBegan", args = "input", arg_types = "InputObject", reflect = event("InputBegan"))]
    pub fn input_began(event: &GuiInputEvent) -> Option<(crate::world_api::InputObject,)> {
        input(event, 0)
    }

    /// Input over it changed (the pointer moved, the wheel turned).
    #[api(event = "InputChanged", args = "input", arg_types = "InputObject", reflect = event("InputChanged"))]
    pub fn input_changed(event: &GuiInputEvent) -> Option<(crate::world_api::InputObject,)> {
        input(event, 1)
    }

    /// Input over it ended.
    #[api(event = "InputEnded", args = "input", arg_types = "InputObject", reflect = event("InputEnded"))]
    pub fn input_ended(event: &GuiInputEvent) -> Option<(crate::world_api::InputObject,)> {
        input(event, 2)
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.focus_signals", read = GuiRef)]
impl GuiRef<'_> {
    /// It took the keyboard focus: a press (a text box, a list), Tab, an
    /// arrow, the D-pad or a script.
    #[api(event = "Focused", reflect = event("Focused"))]
    pub fn focused(event: &GuiInputEvent) -> Option<()> {
        matches!(event.kind, GuiInputKind::Focused).then_some(())
    }

    /// Its context menu is asked for, at (x, y) pixels: a right-click on
    /// it, or the Menu key or Shift+F10 while it has focus (then at its
    /// centre). One event for the pointer and the keyboard.
    #[api(event = "ContextRequested", args = "x, y", arg_types = "number, number", reflect = event("ContextRequested"))]
    pub fn context_requested(event: &GuiInputEvent) -> Option<(i32, i32)> {
        match event.kind {
            GuiInputKind::ContextRequested { x, y } => Some((x, y)),
            _ => None,
        }
    }

    /// It let the focus go: `enterPressed` when the player submitted a text
    /// box; `inputThatCausedFocusLoss` is the Escape key's press when they
    /// cancelled one (nil when focus moved on or a script took it).
    #[api(
        event = "FocusLost", args = "enterPressed, inputThatCausedFocusLoss",
        arg_types = "boolean, InputObject?", reflect = event("FocusLost")
    )]
    pub fn focus_lost(
        event: &GuiInputEvent,
    ) -> Option<(bool, Option<crate::world_api::InputObject>)> {
        match event.kind {
            GuiInputKind::FocusLost {
                enter_pressed,
                cancelled,
            } => Some((
                enter_pressed,
                cancelled.then(crate::world_api::InputObject::escape),
            )),
            _ => None,
        }
    }
}

macro_rules! press_signals {
    ($read:ident, $class:literal, family = $family:literal) => {
        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $read<'_> {
            /// The primary button went down on it, at (x, y) pixels.
            #[api(event = "Pressed", args = "x, y", arg_types = "number, number", reflect = event("Pressed"))]
            pub fn pressed(event: &crate::world::gui_input::GuiInputEvent) -> Option<(i32, i32)> {
                match event.kind {
                    crate::world::gui_input::GuiInputKind::Pressed { x, y } => Some((x, y)),
                    _ => None,
                }
            }

            /// The primary button came up on it, at (x, y) pixels.
            #[api(event = "Released", args = "x, y", arg_types = "number, number", reflect = event("Released"))]
            pub fn released(event: &crate::world::gui_input::GuiInputEvent) -> Option<(i32, i32)> {
                match event.kind {
                    crate::world::gui_input::GuiInputKind::Released { x, y } => Some((x, y)),
                    _ => None,
                }
            }
        }
    };
}

press_signals!(GuiButtonRef, "GuiButton", family = "gui_button.press");
press_signals!(TextBoxRef, "TextBox", family = "text_box.press");

#[asterune_macros::api(class = "GuiButton", family = "gui_button.activation", read = GuiButtonRef)]
impl GuiButtonRef<'_> {
    /// Clicked, tapped or confirmed with a gamepad: one action (no input
    /// object or click count is recorded).
    #[api(
        event = "Activated", args = "inputObject, clickCount", arg_types = "InputObject?, number?",
        reflect = event("Activated")
    )]
    pub fn activated(
        event: &GuiInputEvent,
    ) -> Option<(Option<crate::world_api::InputObject>, Option<f64>)> {
        matches!(event.kind, GuiInputKind::Activated).then_some((None, None))
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.links", read = GuiRef)]
impl GuiRef<'_> {
    /// One of its links was clicked: which one, counting from 1 in the
    /// order the `<a>` tags open in its text (its element must be `Active`
    /// to be clicked).
    #[api(event = "LinkActivated", args = "link", arg_types = "number", reflect = event("LinkActivated"))]
    pub fn link_activated(event: &GuiInputEvent) -> Option<(i32,)> {
        match event.kind {
            GuiInputKind::LinkActivated { link } => Some((i32::from(link),)),
            _ => None,
        }
    }
}

impl super::WorldRead<'_> {
    pub fn gui_input_since(&self, cursor: u64) -> (Vec<GuiInputEvent>, u64) {
        let log = self.world.gui_input();
        (log.since(cursor).copied().collect(), log.end())
    }
}
