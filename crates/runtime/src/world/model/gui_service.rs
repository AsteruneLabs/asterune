use crate::gui::focus::Direction;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::gui_input::GuiInputKind;
use crate::world::model::{EventLog, World};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuiServiceEventKind {
    MenuOpened,
    MenuClosed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiEvent {
    pub target: InstanceId,
    pub kind: GuiServiceEventKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusChange {
    pub visible: bool,
    pub enter_pressed: bool,
    pub cancelled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    pub text: String,
    pub assertive: bool,
}

pub const ANNOUNCEMENTS_KEPT: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiCommand {
    Move(Direction),
    Accept,
}

impl World {
    pub(crate) fn gui_service_id(&self) -> Option<InstanceId> {
        self.data_model.get_service(ClassId::UI)
    }

    fn ui_state(&self) -> Option<&crate::instance::UiComponent> {
        let service = self.gui_service_id()?;
        match &self.node(service)?.component {
            InstanceComponent::UI(ui) => Some(ui),
            _ => None,
        }
    }

    pub fn gui_focus(&self) -> Option<InstanceId> {
        self.ui_state()?
            .focused_object
            .filter(|id| self.node(*id).is_some())
    }

    pub fn gui_focus_visible(&self) -> bool {
        self.ui_state().is_some_and(|ui| ui.focus_visible)
    }

    pub fn keyboard_navigation(&self) -> bool {
        self.ui_state().is_none_or(|ui| ui.keyboard_navigation)
    }

    pub fn focus_ring_style(&self) -> ([f32; 3], f32) {
        self.ui_state()
            .map_or((crate::instance::FOCUS_RING_COLOR, 2.0), |ui| {
                (ui.focus_ring_color, ui.focus_ring_thickness)
            })
    }

    pub fn set_gui_focus(&mut self, target: Option<InstanceId>, change: FocusChange) -> bool {
        let Some(service) = self.gui_service_id() else {
            return false;
        };
        let target = target.filter(|id| {
            self.node(*id)
                .is_some_and(|node| matches!(node.component, InstanceComponent::GuiObject(_)))
        });
        let Some(InstanceComponent::UI(ui)) =
            self.node_mut(service).map(|node| &mut node.component)
        else {
            return false;
        };
        let previous = std::mem::replace(&mut ui.focused_object, target);
        let visible = change.visible && target.is_some();
        let visible_changed = ui.focus_visible != visible;
        ui.focus_visible = visible;
        if visible_changed {
            self.instances_mut().notify_changed(service, "FocusVisible");
        }
        if previous == target {
            return false;
        }
        self.instances_mut()
            .notify_changed(service, "FocusedObject");
        if let Some(previous) = previous.filter(|id| self.node(*id).is_some()) {
            self.record_gui_input(
                previous,
                GuiInputKind::FocusLost {
                    enter_pressed: change.enter_pressed,
                    cancelled: change.cancelled,
                },
            );
        }
        if let Some(target) = target {
            self.record_gui_input(target, GuiInputKind::Focused);
        }
        true
    }

    pub fn set_gui_focus_visible(&mut self, visible: bool) {
        let Some(service) = self.gui_service_id() else {
            return;
        };
        if let Some(InstanceComponent::UI(ui)) =
            self.node_mut(service).map(|node| &mut node.component)
            && ui.focus_visible != (visible && ui.focused_object.is_some())
        {
            let visible = visible && ui.focused_object.is_some();
            ui.focus_visible = visible;
            self.instances_mut().notify_changed(service, "FocusVisible");
        }
    }

    pub fn set_screen_reader(&mut self, listening: bool) {
        let Some(service) = self.gui_service_id() else {
            return;
        };
        if let Some(InstanceComponent::UI(ui)) =
            self.node_mut(service).map(|node| &mut node.component)
            && ui.screen_reader != listening
        {
            ui.screen_reader = listening;
            self.instances_mut()
                .notify_changed(service, "ScreenReaderActive");
        }
    }

    pub fn push_ui_command(&mut self, command: UiCommand) {
        self.ui_commands.push(command);
    }

    pub fn announce(&mut self, text: String, assertive: bool) {
        if self.announcements.len() >= ANNOUNCEMENTS_KEPT {
            self.announcements.pop_front();
        }
        self.announcements
            .push_back(Announcement { text, assertive });
    }

    pub fn announcements(&self) -> impl Iterator<Item = &Announcement> {
        self.announcements.iter()
    }

    pub fn take_announcements(&mut self) -> Vec<Announcement> {
        self.announcements.drain(..).collect()
    }

    pub fn note_focus_first(&mut self, within: InstanceId, guessed: InstanceId) {
        self.focus_first = Some((within, guessed));
    }

    pub fn take_focus_first(&mut self) -> Option<(InstanceId, InstanceId)> {
        self.focus_first.take()
    }

    pub fn take_ui_commands(&mut self) -> Vec<UiCommand> {
        std::mem::take(&mut self.ui_commands)
    }

    pub(crate) fn set_menu_open(&mut self, service: InstanceId, open: bool) {
        let Some(InstanceComponent::UI(gui)) =
            self.node_mut(service).map(|node| &mut node.component)
        else {
            return;
        };
        if gui.menu_open == open {
            return;
        }
        gui.menu_open = open;
        self.instances_mut().notify_changed(service, "MenuIsOpen");
        self.gui_service_events.push(UiEvent {
            target: service,
            kind: if open {
                GuiServiceEventKind::MenuOpened
            } else {
                GuiServiceEventKind::MenuClosed
            },
        });
    }

    pub fn gui_service_events(&self) -> &EventLog<UiEvent> {
        &self.gui_service_events
    }
}
