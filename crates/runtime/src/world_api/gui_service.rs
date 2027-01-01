use super::WorldError;
use crate::instance::{InstanceComponent, InstanceId};
use crate::world::World;

fn state(world: &World, id: InstanceId) -> Result<&crate::instance::UiComponent, WorldError> {
    match world.node(id) {
        Some(node) => match &node.component {
            InstanceComponent::UI(gui) => Ok(gui),
            _ => Err(WorldError::WrongClass {
                expected: "UI",
                found: node.class.name(),
                id,
            }),
        },
        None => Err(WorldError::Gone { class: "UI", id }),
    }
}

#[derive(Clone, Copy)]
pub struct UiRef<'w> {
    world: &'w World,
    id: InstanceId,
}

impl<'w> UiRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        state(world, id)?;
        Ok(Self { world, id })
    }

    fn state(&self) -> &'w crate::instance::UiComponent {
        state(self.world, self.id).expect("checked when the view was made")
    }

    pub fn keyboard_navigation(&self) -> bool {
        self.state().keyboard_navigation
    }

    pub fn touch_controls_enabled(&self) -> bool {
        self.state().touch_controls_enabled
    }

    pub fn focused_object(&self) -> Option<super::Handle<super::GuiObject>> {
        let id = self.state().focused_object?;
        self.world.node(id)?;
        Some(super::Handle::new(self.world.scene_id(), id))
    }

    pub fn focus_ring_color(&self) -> crate::world_api::Color {
        crate::world_api::Color::from_array(self.state().focus_ring_color)
    }

    pub fn focus_ring_thickness(&self) -> f32 {
        self.state().focus_ring_thickness
    }
}

pub struct UiMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> UiMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    fn state_mut(&mut self) -> Result<&mut crate::instance::UiComponent, WorldError> {
        state(self.world, self.id)?;
        match &mut self.world.node_mut(self.id).expect("checked").component {
            InstanceComponent::UI(gui) => Ok(gui),
            _ => unreachable!("checked"),
        }
    }

    fn set_flag(
        &mut self,
        name: &'static str,
        value: bool,
        field: fn(&mut crate::instance::UiComponent) -> &mut bool,
    ) -> Result<(), WorldError> {
        *field(self.state_mut()?) = value;
        self.world.instances_mut().notify_changed(self.id, name);
        Ok(())
    }
}

#[asterune_macros::api(class = "UI", family = "gui_service.focus", read = UiRef)]
impl UiMut<'_> {
    /// Whether Tab, F6, the arrows and a gamepad's D-pad move the focus
    /// between the interface's elements (a game whose own controls use them
    /// turns it off).
    #[api(property = "KeyboardNavigation", replicate, get = keyboard_navigation, reflect = property("KeyboardNavigation", Variant::Bool(true)))]
    pub fn set_keyboard_navigation(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set_flag("KeyboardNavigation", enabled, |gui| {
            &mut gui.keyboard_navigation
        })
    }

    /// The element with the keyboard focus (a button, a text box, a list),
    /// or nil. Setting it moves the focus: the old element hears
    /// `FocusLost`, the new one `Focused`; one that cannot hold focus
    /// (hidden, not `Focusable`) lets it go again.
    #[api(property = "FocusedObject", get = focused_object, reflect = property("FocusedObject", Variant::Instance(None)))]
    pub fn set_focused_object(
        &mut self,
        focused: Option<crate::world_api::Handle<crate::world_api::GuiObject>>,
    ) -> Result<(), WorldError> {
        state(self.world, self.id)?;
        let focused = focused
            .map(|handle| super::handle::resolve(self.world, handle))
            .transpose()?;
        let visible = self.world.gui_focus_visible();
        self.world.set_gui_focus(
            focused,
            crate::world::FocusChange {
                visible,
                ..Default::default()
            },
        );
        Ok(())
    }

    /// The colour of the ring round the focused element.
    #[api(property = "FocusRingColor", replicate, get = focus_ring_color, reflect = property("FocusRingColor", Variant::Color(crate::instance::FOCUS_RING_COLOR)))]
    pub fn set_focus_ring_color(
        &mut self,
        color: crate::world_api::Color,
    ) -> Result<(), WorldError> {
        let color = color.to_array().map(|channel| channel.clamp(0.0, 1.0));
        self.state_mut()?.focus_ring_color = color;
        self.world
            .instances_mut()
            .notify_changed(self.id, "FocusRingColor");
        Ok(())
    }

    /// How thick the focus ring is, in pixels (0 to 8).
    #[api(property = "FocusRingThickness", replicate, get = focus_ring_thickness, reflect = property("FocusRingThickness", Variant::Float(2.0)))]
    pub fn set_focus_ring_thickness(&mut self, thickness: f32) -> Result<(), WorldError> {
        if !thickness.is_finite() {
            return Err(WorldError::Invalid {
                property: "FocusRingThickness",
                reason: "must be finite".into(),
            });
        }
        self.state_mut()?.focus_ring_thickness = thickness.clamp(0.0, 8.0);
        self.world
            .instances_mut()
            .notify_changed(self.id, "FocusRingThickness");
        Ok(())
    }

    /// Focuses the first element in Tab order at or under `within` (the
    /// lowest positive FocusOrder, else the first in reading order), as the
    /// keyboard would: the ring shows. Nothing changes when it has none.
    /// Focus moves at once to the first in the tree's order; once the
    /// interface is laid out, to the first in reading order if that differs.
    #[api(method = "FocusFirst", args = "within", parallel = "SerialOnly", reflect = method("FocusFirst"))]
    pub fn focus_first(
        &mut self,
        within: crate::world_api::Handle<crate::world_api::Instance>,
    ) -> Result<(), WorldError> {
        state(self.world, self.id)?;
        let Ok(within) = super::handle::resolve(self.world, within) else {
            return Ok(());
        };
        let Some(guessed) = crate::gui::focus::first_in_tree(self.world.instances(), within) else {
            return Ok(());
        };
        self.world.set_gui_focus(
            Some(guessed),
            crate::world::FocusChange {
                visible: true,
                ..Default::default()
            },
        );
        self.world.note_focus_first(within, guessed);
        Ok(())
    }
}

#[asterune_macros::api(class = "UI", family = "gui_service.screen", read = UiRef)]
impl UiMut<'_> {
    /// Whether the default on-screen touch controls show (a game with its
    /// own turns them off).
    #[api(property = "TouchControlsEnabled", replicate, get = touch_controls_enabled, reflect = property("TouchControlsEnabled", Variant::Bool(true)))]
    pub fn set_touch_controls_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set_flag("TouchControlsEnabled", enabled, |gui| {
            &mut gui.touch_controls_enabled
        })
    }

    /// Opens or closes the game menu (`MenuOpened`/`MenuClosed` fire on a
    /// change).
    #[api(method = "SetMenuIsOpen", parallel = "SerialOnly", reflect = method("SetMenuIsOpen"))]
    pub fn set_menu_is_open(&mut self, open: bool) -> Result<(), WorldError> {
        state(self.world, self.id)?;
        self.world.set_menu_open(self.id, open);
        Ok(())
    }

    /// Sets the screen's inset, in pixels from each edge.
    #[api(method = "SetGlobalGuiInset", parallel = "SerialOnly", reflect = method("SetGlobalGuiInset"))]
    pub fn set_global_gui_inset(
        &mut self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    ) -> Result<(), WorldError> {
        self.state_mut()?.gui_inset = [x1 as f32, y1 as f32, x2 as f32, y2 as f32];
        Ok(())
    }
}

#[asterune_macros::api(class = "UI", family = "gui_service.queries", read = UiRef)]
impl UiRef<'_> {
    /// Whether focus last moved by the keyboard or a gamepad, so its ring
    /// shows (as CSS `:focus-visible`); false after a press of the pointer.
    #[api(property = "FocusVisible", read_only, reflect = property("FocusVisible", Variant::Bool(false)).read_only())]
    pub fn focus_visible(&self) -> bool {
        self.state().focus_visible
    }

    /// Whether a screen reader (Orca, NVDA, Narrator, VoiceOver) is
    /// listening to this window: a game can describe more, or say what a
    /// picture shows. It changes while the game runs.
    #[api(property = "ScreenReaderActive", read_only, reflect = property("ScreenReaderActive", Variant::Bool(false)).read_only())]
    pub fn screen_reader_active(&self) -> bool {
        self.state().screen_reader
    }

    /// Whether the game menu covers the screen.
    #[api(property = "MenuIsOpen", read_only, reflect = property("MenuIsOpen", Variant::Bool(false)).read_only())]
    pub fn menu_is_open(&self) -> bool {
        self.state().menu_open
    }

    /// The screen's size in pixels.
    #[api(method = "GetScreenResolution", parallel = "ReadParallel", reflect = method("GetScreenResolution"))]
    pub fn get_screen_resolution(&self) -> Result<glam::Vec2, WorldError> {
        Ok(glam::Vec2::from_array(self.state().screen_resolution))
    }

    /// The screen's inset: the top-left's, then the bottom-right's, in
    /// pixels.
    #[api(
        method = "GetGuiInset", parallel = "ReadParallel", returns = "(Vector2, Vector2)",
        reflect = method("GetGuiInset")
    )]
    pub fn get_gui_inset(&self) -> Result<(glam::Vec2, glam::Vec2), WorldError> {
        let [x1, y1, x2, y2] = self.state().gui_inset;
        Ok((glam::Vec2::new(x1, y1), glam::Vec2::new(x2, y2)))
    }

    /// Whether this build runs on Windows.
    #[api(method = "IsWindows", parallel = "ReadParallel", reflect = method("IsWindows"))]
    pub fn is_windows(&self) -> Result<bool, WorldError> {
        Ok(cfg!(windows))
    }

    /// Whether the player sits across the room from the screen (a console
    /// or a television).
    #[api(method = "IsTenFootInterface", parallel = "ReadParallel", reflect = method("IsTenFootInterface"))]
    pub fn is_ten_foot_interface(&self) -> Result<bool, WorldError> {
        Ok(self.world.input().devices().ten_foot)
    }

    /// Whether that piece of the core interface is on; `All` only while
    /// every HUD piece is.
    #[api(method = "GetBuiltInEnabled", args = "value", arg_types = "EnumItem", parallel = "ReadParallel", reflect = method("GetBuiltInEnabled"))]
    pub fn get_built_in_enabled(
        &self,
        gui: crate::world_api::BuiltInUI,
    ) -> Result<bool, WorldError> {
        Ok(self.world.data_model.built_in_enabled(gui.value()))
    }
}

#[asterune_macros::api(class = "UI", family = "gui_service.core", read = UiRef)]
impl UiMut<'_> {
    /// Turns a piece of the core interface on or off on this peer: `All`
    /// the whole HUD, the chrome one piece at a time.
    #[api(method = "SetBuiltInEnabled", arg_types = "EnumItem, boolean", parallel = "SerialOnly", reflect = method("SetBuiltInEnabled"))]
    pub fn set_built_in_enabled(
        &mut self,
        built_in: crate::world_api::BuiltInUI,
        enabled: bool,
    ) -> Result<(), WorldError> {
        state(self.world, self.id)?;
        self.world
            .data_model
            .set_built_in_enabled(built_in.value(), enabled);
        self.world
            .instances_mut()
            .notify_changed(self.id, "BuiltInEnabled");
        Ok(())
    }

    /// Asks the host to reset this player's character, leave the game or
    /// rejoin it. A player's peer alone may.
    #[api(
        method = "RequestCoreAction", arg_types = "string", parallel = "SerialOnly",
        reflect = method("RequestCoreAction")
    )]
    pub fn request_core_action(
        &mut self,
        action: crate::session::CoreActionRequest,
    ) -> Result<(), WorldError> {
        state(self.world, self.id)?;
        player_peer(self.world, "RequestCoreAction")?;
        self.world.request_core_action(action);
        Ok(())
    }

    /// Asks the host to change one of the player's settings (a name of
    /// letters, digits and underscores, up to 64; a text value up to 64
    /// characters); the host checks it.
    #[api(
        method = "SetCoreSetting", arg_types = "string, boolean | number | string",
        parallel = "SerialOnly", reflect = method("SetCoreSetting")
    )]
    pub fn set_core_setting(
        &mut self,
        name: String,
        value: crate::session::CoreSettingValue,
    ) -> Result<(), WorldError> {
        use crate::session::CoreSettingValue;
        state(self.world, self.id)?;
        let name: String = name
            .trim()
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .take(64)
            .collect();
        if name.is_empty() {
            return Err(WorldError::Refused {
                operation: "SetCoreSetting",
                reason: "SetCoreSetting expects a name".into(),
            });
        }
        let value = match value {
            CoreSettingValue::Number(value) if !value.is_finite() => {
                return Err(WorldError::Refused {
                    operation: "SetCoreSetting",
                    reason: "SetCoreSetting expects a boolean, number or string".into(),
                });
            }
            CoreSettingValue::Text(text) => CoreSettingValue::Text(text.chars().take(64).collect()),
            value => value,
        };
        self.world
            .request_core_setting(crate::session::CoreSettingRequest { name, value });
        Ok(())
    }

    /// Has a screen reader say `text`: politely after what it is saying
    /// (`"polite"`, the default), or at once (`"assertive"`). Nothing is
    /// drawn; without a screen reader it is dropped.
    #[api(method = "Announce", args = "text, priority", parallel = "SerialOnly", reflect = method("Announce"))]
    pub fn announce(&mut self, text: String, priority: Option<String>) -> Result<(), WorldError> {
        state(self.world, self.id)?;
        let assertive = match priority.as_deref() {
            None | Some("polite") => false,
            Some("assertive") => true,
            Some(other) => {
                return Err(WorldError::Refused {
                    operation: "Announce",
                    reason: format!("the priority is \"polite\" or \"assertive\", not {other:?}"),
                });
            }
        };
        let text: String = text.trim().chars().take(500).collect();
        if !text.is_empty() {
            self.world.announce(text, assertive);
        }
        Ok(())
    }

    /// Says `message` in chat as this player (control characters dropped,
    /// up to 200 characters). A player's peer alone may.
    #[api(method = "SendCoreChatMessage", parallel = "SerialOnly", reflect = method("SendCoreChatMessage"))]
    pub fn send_core_chat_message(&mut self, message: String) -> Result<(), WorldError> {
        state(self.world, self.id)?;
        player_peer(self.world, "SendCoreChatMessage")?;
        self.world.request_chat(&crate::world::chat_text(&message))
    }
}

fn player_peer(world: &World, operation: &'static str) -> Result<(), WorldError> {
    if world.data_model.context() == crate::datamodel::RuntimeContext::Server
        && !world.has_local_player()
    {
        return Err(WorldError::Refused {
            operation,
            reason: format!("{operation} is client-only"),
        });
    }
    Ok(())
}

#[asterune_macros::api(class = "UI", family = "gui_service.signals", read = UiRef)]
impl UiRef<'_> {
    /// Fires when the game menu opens.
    #[api(event = "MenuOpened", reflect = event("MenuOpened"))]
    pub fn menu_opened(event: &crate::world::UiEvent) -> Option<()> {
        matches!(event.kind, crate::world::GuiServiceEventKind::MenuOpened).then_some(())
    }

    /// Fires when the game menu closes.
    #[api(event = "MenuClosed", reflect = event("MenuClosed"))]
    pub fn menu_closed(event: &crate::world::UiEvent) -> Option<()> {
        matches!(event.kind, crate::world::GuiServiceEventKind::MenuClosed).then_some(())
    }
}

impl<'w> super::WorldRead<'w> {
    pub fn ui(&self) -> Result<UiRef<'w>, WorldError> {
        let id = self.world.gui_service_id().ok_or(WorldError::Gone {
            class: "UI",
            id: InstanceId::default(),
        })?;
        UiRef::of(self.world, id)
    }

    pub fn ui_events_since(&self, cursor: u64) -> (Vec<crate::world::UiEvent>, u64) {
        let log = self.world.gui_service_events();
        (log.since(cursor).copied().collect(), log.end())
    }
}

impl super::WorldEdit<'_> {
    pub fn ui_mut(&mut self) -> Result<UiMut<'_>, WorldError> {
        let id = self.world.gui_service_id().ok_or(WorldError::Gone {
            class: "UI",
            id: InstanceId::default(),
        })?;
        state(self.world, id)?;
        Ok(UiMut::unchecked(self.world, id))
    }
}
