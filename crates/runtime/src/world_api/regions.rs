use super::WorldError;
use super::component_view::component_view;
use super::finite;
use crate::instance::LightingScenarioComponent;

component_view!(
    LightingScenarioRef,
    LightingScenarioMut,
    LightingScenarioComponent,
    "LightingScenario",
    lighting_scenario,
    lighting_scenario_mut
);

impl LightingScenarioRef<'_> {
    pub fn enabled(&self) -> bool {
        self.component.enabled
    }
    pub fn brightness(&self) -> f32 {
        self.component.brightness
    }
    pub fn fade_time(&self) -> f32 {
        self.component.fade_time
    }
}

#[asterune_macros::api(class = "LightingScenario", family = "lighting_scenario.blend", read = LightingScenarioRef)]
impl LightingScenarioMut<'_> {
    /// Whether it is the lighting in use.
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(LightingScenarioComponent::default().enabled))
    )]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set("Enabled", enabled, |scenario| &mut scenario.enabled)
    }

    /// How strongly its baked light counts (0 to 16).
    #[api(
        property = "Brightness", get = brightness, replicate, changed,
        reflect = appearance("Brightness", Variant::Float(f64::from(LightingScenarioComponent::default().brightness)))
    )]
    pub fn set_brightness(&mut self, brightness: f32) -> Result<(), WorldError> {
        let brightness = finite("Brightness", brightness)?.clamp(0.0, 16.0);
        self.set("Brightness", brightness, |scenario| {
            &mut scenario.brightness
        })
    }

    /// How long it takes to fade in, in seconds (0 to 60).
    #[api(
        property = "FadeTime", get = fade_time, replicate, changed,
        reflect = property("FadeTime", Variant::Float(f64::from(LightingScenarioComponent::default().fade_time)))
    )]
    pub fn set_fade_time(&mut self, seconds: f32) -> Result<(), WorldError> {
        let seconds = finite("FadeTime", seconds)?.clamp(0.0, 60.0);
        self.set("FadeTime", seconds, |scenario| &mut scenario.fade_time)
    }
}

impl super::WorldRead<'_> {
    pub fn instance_signals_since(
        &self,
        cursor: u64,
    ) -> (
        Vec<(
            super::Handle<super::Instance>,
            crate::world::instance_signals::InstanceSignal,
        )>,
        u64,
    ) {
        let log = self.world.instance_signals();
        (
            log.since(cursor)
                .map(|(id, signal)| (super::Handle::new(self.id(), *id), *signal))
                .collect(),
            log.end(),
        )
    }
}
