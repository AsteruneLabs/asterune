use super::EngineEnum;
use super::component_view::component_view;
use super::math::Vec2;
use super::object::setters;
use super::{ComponentMut, ComponentRef, PlayerId, ProximityPrompt, WorldError, WorldRead};
use crate::instance::PromptsComponent;

pub type ProximityPromptRef<'w> = ComponentRef<'w, ProximityPrompt>;
pub type ProximityPromptMut<'w> = ComponentMut<'w, ProximityPrompt>;

component_view!(PromptsRef, PromptsMut, PromptsComponent, "Prompts");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyCode(pub u32);

impl super::EngineEnum for KeyCode {
    const ENUM: &'static str = "KeyCode";

    fn items() -> &'static [(&'static str, u32)] {
        crate::enums::KEY_CODES
    }

    fn from_value(value: u32) -> Option<Self> {
        crate::enums::KEY_CODES
            .iter()
            .any(|(_, candidate)| *candidate == value)
            .then_some(Self(value))
    }

    fn value(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InputType(pub u32);

impl super::EngineEnum for InputType {
    const ENUM: &'static str = "UserInputType";

    fn items() -> &'static [(&'static str, u32)] {
        crate::enums::USER_INPUT_TYPES
    }

    fn from_value(value: u32) -> Option<Self> {
        crate::enums::USER_INPUT_TYPES
            .iter()
            .any(|(_, candidate)| *candidate == value)
            .then_some(Self(value))
    }

    fn value(self) -> u32 {
        self.0
    }
}

super::engine_enum::engine_enum! {
    ProximityPromptExclusivity = "ProximityPromptExclusivity", crate::enums::PROXIMITY_PROMPT_EXCLUSIVITY {
        OnePerButton = 0,
        OneGlobally = 1,
        AlwaysShow = 2,
    }
}

super::engine_enum::engine_enum! {
    ProximityPromptStyle = "ProximityPromptStyle", crate::enums::PROXIMITY_PROMPT_STYLES {
        Default = 0,
        Custom = 1,
    }
}

impl ComponentRef<'_, ProximityPrompt> {
    pub fn keyboard_key(&self) -> &'static str {
        crate::enums::KEY_CODES
            .iter()
            .find(|(_, value)| *value == self.keyboard_key_code)
            .map_or("E", |(name, _)| name)
    }

    pub fn exclusivity(&self) -> ProximityPromptExclusivity {
        ProximityPromptExclusivity::from_value(u32::from(self.exclusivity))
            .unwrap_or(ProximityPromptExclusivity::OnePerButton)
    }

    pub fn style(&self) -> ProximityPromptStyle {
        ProximityPromptStyle::from_value(u32::from(self.style))
            .unwrap_or(ProximityPromptStyle::Default)
    }

    pub fn hold(&self) -> Option<(PlayerId, f32)> {
        let (player, since) = self.world().prompt_hold(self.id())?;
        let held = (self.world().clock() - since) as f32;
        let progress = if self.hold_duration > 0.0 {
            (held / self.hold_duration).clamp(0.0, 1.0)
        } else {
            1.0
        };
        Some((PlayerId(player), progress))
    }
}

setters!(ProximityPrompt {
    set_enabled(enabled: bool) => "ProximityPrompt.Enabled";
    set_action_text(action_text: String) => "ProximityPrompt.ActionText";
    set_object_text(object_text: String) => "ProximityPrompt.ObjectText";
    set_hold_duration(hold_duration: f32) => "ProximityPrompt.HoldDuration", check at_least_zero("HoldDuration");
    set_max_activation_distance(max_activation_distance: f32) => "ProximityPrompt.MaxActivationDistance", check at_least_zero("MaxActivationDistance");
    set_requires_line_of_sight(requires_line_of_sight: bool) => "ProximityPrompt.RequiresLineOfSight";
    set_clickable_prompt(clickable_prompt: bool) => "ProximityPrompt.ClickablePrompt";
});

fn at_least_zero(property: &'static str) -> impl Fn(f32) -> Result<f32, WorldError> {
    move |value| {
        if value.is_nan() {
            return Err(WorldError::Invalid {
                property,
                reason: "must be a number".into(),
            });
        }
        Ok(value.max(0.0))
    }
}

impl ComponentMut<'_, ProximityPrompt> {
    pub fn set_keyboard_key_code(&mut self, key: KeyCode) -> Result<(), WorldError> {
        self.edit("ProximityPrompt.KeyboardKeyCode", |prompt| {
            prompt.keyboard_key_code = key.0;
        })
    }

    pub fn set_gamepad_key_code(&mut self, key: KeyCode) -> Result<(), WorldError> {
        self.edit("ProximityPrompt.GamepadKeyCode", |prompt| {
            prompt.gamepad_key_code = key.0;
        })
    }

    pub fn set_exclusivity(
        &mut self,
        exclusivity: ProximityPromptExclusivity,
    ) -> Result<(), WorldError> {
        self.edit("ProximityPrompt.Exclusivity", |prompt| {
            prompt.exclusivity = exclusivity.value() as u8;
        })
    }

    pub fn set_style(&mut self, style: ProximityPromptStyle) -> Result<(), WorldError> {
        self.edit("ProximityPrompt.Style", |prompt| {
            prompt.style = style.value() as u8;
        })
    }

    pub fn set_ui_offset(&mut self, offset: Vec2) -> Result<(), WorldError> {
        self.edit("ProximityPrompt.UIOffset", |prompt| {
            prompt.ui_offset = offset.to_array();
        })
    }

    pub fn begin_hold(&mut self) -> bool {
        let id = self.id();
        let world = self.world_mut();
        let player = world.local_player_id().unwrap_or_default();
        let now = world.clock();
        world.begin_prompt_hold(id, player, now)
    }

    pub fn end_hold(&mut self) -> bool {
        let id = self.id();
        self.world_mut().end_prompt_hold(id).is_some()
    }
}

impl PromptsRef<'_> {
    pub fn enabled(&self) -> bool {
        self.component.enabled
    }
    pub fn max_prompts_visible(&self) -> u32 {
        self.component.max_prompts_visible as u32
    }
    pub fn card(&self) -> String {
        self.component.card.clone()
    }
}

#[asterune_macros::api(
    class = "Prompts", family = "proximity_prompt_service.options",
    read = PromptsRef
)]
impl PromptsMut<'_> {
    /// Whether any prompt shows on this machine.
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(true)).in_category(PropertyCategory::Behavior)
    )]
    pub fn set_enabled(&mut self, on: bool) -> Result<(), WorldError> {
        self.set("Enabled", on, |service| &mut service.enabled)
    }

    /// The most prompts shown at once (AlwaysShow ones aside).
    #[api(
        property = "MaxPromptsVisible", get = max_prompts_visible, ty = "number", replicate, changed,
        reflect = property("MaxPromptsVisible", Variant::Int(4)).in_category(PropertyCategory::Behavior)
    )]
    pub fn set_max_prompts_visible(&mut self, count: u32) -> Result<(), WorldError> {
        self.set("MaxPromptsVisible", count as usize, |service| {
            &mut service.max_prompts_visible
        })
    }

    /// The UI scene a prompt's card is drawn from, in place of the engine's
    /// own (empty: the engine's). Its root is a GUI object; `TextLabel`s
    /// named `Action`, `Object` and `Key` in it get the prompt's words and
    /// key, and the root's `Progress` attribute how far a hold has got
    /// (0 to 1).
    #[api(
        property = "Card", get = card, replicate, changed,
        reflect = property("Card", Variant::String(String::new())).in_category(PropertyCategory::Appearance)
    )]
    pub fn set_card(&mut self, scene: String) -> Result<(), WorldError> {
        self.set("Card", scene, |service| &mut service.card)
    }
}

#[asterune_macros::api(
    class = "Prompts", family = "proximity_prompt_service.shown",
    read = PromptsRef
)]
impl PromptsRef<'_> {
    /// The Objects whose prompt shows now. One may show before a script connects to
    /// PromptShown (a player who joins beside it), so an interface that
    /// draws prompts starts from these.
    #[api(
        method = "GetShown", returns = "{ Object }", parallel = "ReadParallel",
        reflect = method("GetShown")
    )]
    pub fn get_shown(
        &self,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Object>>, WorldError> {
        let scene = self.world.scene_id();
        Ok(self
            .world
            .shown_prompts()
            .into_iter()
            .map(|id| crate::world_api::Handle::new(scene, id))
            .collect())
    }
}

#[asterune_macros::api(
    class = "Prompts", family = "proximity_prompt_service.signals",
    read = PromptsRef
)]
impl PromptsRef<'_> {
    /// Fires when a prompt shows.
    #[api(
        event = "PromptShown", args = "object, inputType", arg_types = "Object, EnumItem",
        reflect = event("PromptShown")
    )]
    pub fn prompt_shown(
        event: &(crate::world_api::SceneId, crate::world_api::PromptEvent),
    ) -> Option<(
        crate::world_api::Handle<crate::world_api::Object>,
        crate::world_api::InputType,
    )> {
        match event.1 {
            crate::world_api::PromptEvent::Shown {
                prompt, input_type, ..
            } => Some((
                crate::world_api::Handle::new(event.0, prompt),
                crate::world_api::InputType(input_type),
            )),
            _ => None,
        }
    }

    /// Fires when a prompt hides.
    #[api(
        event = "PromptHidden", args = "object", arg_types = "Object",
        reflect = event("PromptHidden")
    )]
    pub fn prompt_hidden(
        event: &(crate::world_api::SceneId, crate::world_api::PromptEvent),
    ) -> Option<(crate::world_api::Handle<crate::world_api::Object>,)> {
        match event.1 {
            crate::world_api::PromptEvent::Hidden { prompt } => {
                Some((crate::world_api::Handle::new(event.0, prompt),))
            }
            _ => None,
        }
    }

    /// Fires when a player begins holding a prompt.
    #[api(
        event = "PromptButtonHoldBegan", args = "object, playerWhoTriggered",
        arg_types = "Object, Player", reflect = event("PromptButtonHoldBegan")
    )]
    pub fn prompt_button_hold_began(
        event: &(crate::world_api::SceneId, crate::world_api::PromptEvent),
    ) -> Option<(
        crate::world_api::Handle<crate::world_api::Object>,
        crate::world_api::PlayerId,
    )> {
        match event.1 {
            crate::world_api::PromptEvent::HoldBegan { prompt, player } => Some((
                crate::world_api::Handle::new(event.0, prompt),
                crate::world_api::PlayerId(player),
            )),
            _ => None,
        }
    }

    /// Fires when a hold on a prompt ends, by triggering or not.
    #[api(
        event = "PromptButtonHoldEnded", args = "object, playerWhoTriggered",
        arg_types = "Object, Player", reflect = event("PromptButtonHoldEnded")
    )]
    pub fn prompt_button_hold_ended(
        event: &(crate::world_api::SceneId, crate::world_api::PromptEvent),
    ) -> Option<(
        crate::world_api::Handle<crate::world_api::Object>,
        crate::world_api::PlayerId,
    )> {
        match event.1 {
            crate::world_api::PromptEvent::HoldEnded { prompt, player }
            | crate::world_api::PromptEvent::Triggered { prompt, player } => Some((
                crate::world_api::Handle::new(event.0, prompt),
                crate::world_api::PlayerId(player),
            )),
            _ => None,
        }
    }

    /// Fires when a prompt is used.
    #[api(
        event = "PromptTriggered", args = "object, playerWhoTriggered",
        arg_types = "Object, Player", reflect = event("PromptTriggered")
    )]
    pub fn prompt_triggered(
        event: &(crate::world_api::SceneId, crate::world_api::PromptEvent),
    ) -> Option<(
        crate::world_api::Handle<crate::world_api::Object>,
        crate::world_api::PlayerId,
    )> {
        match event.1 {
            crate::world_api::PromptEvent::Triggered { prompt, player } => Some((
                crate::world_api::Handle::new(event.0, prompt),
                crate::world_api::PlayerId(player),
            )),
            _ => None,
        }
    }

    /// Fires when a hold on a prompt ends without triggering.
    #[api(
        event = "PromptTriggerEnded", args = "object, playerWhoTriggered",
        arg_types = "Object, Player", reflect = event("PromptTriggerEnded")
    )]
    pub fn prompt_trigger_ended(
        event: &(crate::world_api::SceneId, crate::world_api::PromptEvent),
    ) -> Option<(
        crate::world_api::Handle<crate::world_api::Object>,
        crate::world_api::PlayerId,
    )> {
        match event.1 {
            crate::world_api::PromptEvent::HoldEnded { prompt, player } => Some((
                crate::world_api::Handle::new(event.0, prompt),
                crate::world_api::PlayerId(player),
            )),
            _ => None,
        }
    }
}

impl WorldRead<'_> {
    pub fn prompt_card_scene(&self) -> String {
        self.world
            .data_model
            .get_service(crate::instance::ClassId::Prompts)
            .and_then(|id| PromptsRef::of(self.world, id).ok())
            .map(|prompts| prompts.card())
            .unwrap_or_default()
    }
}
