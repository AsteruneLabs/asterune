use super::component_view::component_view;
use super::math::Color;
use super::{WorldEdit, WorldError, WorldRead};
use crate::instance::{LightingRecord, SceneEnvironment};

component_view!(
    EnvironmentRef,
    EnvironmentMut,
    SceneEnvironment,
    "Environment",
    environment,
    environment_mut
);

fn color(rgb: [f32; 3]) -> Color {
    Color::new(rgb[0], rgb[1], rgb[2])
}

fn clamped(color: Color) -> [f32; 3] {
    color.to_array().map(|channel| channel.clamp(0.0, 1.0))
}

impl EnvironmentRef<'_> {
    fn record(&self) -> &LightingRecord {
        &self.component.record
    }

    pub fn brightness(&self) -> f32 {
        self.record().brightness
    }

    pub fn ambient(&self) -> Color {
        color(self.record().ambient)
    }

    pub fn outdoor_ambient(&self) -> Color {
        color(self.record().outdoor_ambient)
    }

    pub fn fog_color(&self) -> Color {
        color(self.record().fog_color)
    }

    pub fn fog_start(&self) -> f32 {
        self.record().fog_start
    }

    pub fn fog_end(&self) -> f32 {
        self.record().fog_end
    }

    pub fn clock_time(&self) -> f32 {
        self.record().clock_time
    }

    pub fn geographic_latitude(&self) -> f32 {
        self.record().geographic_latitude
    }

    pub fn global_shadows(&self) -> bool {
        self.record().global_shadows
    }

    pub fn outlines(&self) -> bool {
        self.record().outlines
    }

    fn sun(&self) -> glam::Vec3 {
        crate::world::sun_direction(self.record().clock_time, self.record().geographic_latitude)
    }
}

impl EnvironmentMut<'_> {
    fn edit(&mut self, change: impl FnOnce(&mut LightingRecord)) -> Result<(), WorldError> {
        let id = self.id;
        let Some(environment) = self
            .world
            .instances_mut()
            .component_mut::<SceneEnvironment>(id)
        else {
            return Err(super::component_view::wrong(self.world, id, "Environment"));
        };
        let before = environment.record;
        change(&mut environment.record);
        let after = environment.record;
        for property in after.changed_properties(&before) {
            self.world.instances_mut().notify_changed(id, property);
        }
        Ok(())
    }
}

#[asterune_macros::api(class = "Environment", family = "lighting.environment", read = EnvironmentRef)]
impl EnvironmentMut<'_> {
    /// How bright the sun and moon light the world (at least 0).
    #[api(
        property = "Brightness", get = brightness, replicate, changed,
        reflect = appearance("Brightness", Variant::Float(1.0))
    )]
    pub fn set_brightness(&mut self, brightness: f32) -> Result<(), WorldError> {
        if brightness.is_finite() {
            self.edit(|lighting| lighting.brightness = brightness.max(0.0))?;
        }
        Ok(())
    }

    /// The light everywhere, indoors included.
    #[api(
        property = "Ambient", get = ambient, replicate, changed,
        reflect = appearance("Ambient", Variant::Color([0.4; 3]))
    )]
    pub fn set_ambient(&mut self, ambient: Color) -> Result<(), WorldError> {
        self.edit(|lighting| lighting.ambient = clamped(ambient))?;
        Ok(())
    }

    /// The light outdoors, under the sky.
    #[api(
        property = "OutdoorAmbient", get = outdoor_ambient, replicate, changed,
        reflect = appearance("OutdoorAmbient", Variant::Color([0.5; 3]))
    )]
    pub fn set_outdoor_ambient(&mut self, ambient: Color) -> Result<(), WorldError> {
        self.edit(|lighting| lighting.outdoor_ambient = clamped(ambient))?;
        Ok(())
    }

    /// The fog's colour.
    #[api(
        property = "FogColor", get = fog_color, replicate, changed,
        reflect = appearance("FogColor", Variant::Color([0.75; 3]))
    )]
    pub fn set_fog_color(&mut self, color: Color) -> Result<(), WorldError> {
        self.edit(|lighting| lighting.fog_color = clamped(color))?;
        Ok(())
    }

    /// Where the fog begins, in metres from the camera.
    #[api(
        property = "FogStart", get = fog_start, replicate, changed,
        reflect = appearance("FogStart", Variant::Float(0.0))
    )]
    pub fn set_fog_start(&mut self, metres: f32) -> Result<(), WorldError> {
        if metres.is_finite() {
            self.edit(|lighting| lighting.fog_start = metres)?;
        }
        Ok(())
    }

    /// Where the fog hides everything, in metres from the camera.
    #[api(
        property = "FogEnd", get = fog_end, replicate, changed,
        reflect = appearance("FogEnd", Variant::Float(28_000.0))
    )]
    pub fn set_fog_end(&mut self, metres: f32) -> Result<(), WorldError> {
        if metres.is_finite() {
            self.edit(|lighting| lighting.fog_end = metres)?;
        }
        Ok(())
    }

    /// The time of day, in hours (0 to 24).
    #[api(
        property = "ClockTime", get = clock_time, replicate, changed,
        reflect = property("ClockTime", Variant::Float(14.0))
    )]
    pub fn set_clock_time(&mut self, hours: f32) -> Result<(), WorldError> {
        if hours.is_finite() {
            self.edit(|lighting| lighting.clock_time = hours.clamp(0.0, 24.0))?;
        }
        Ok(())
    }

    /// Where on the globe the place is, in degrees (-90 to 90): it moves
    /// the sun's path.
    #[api(
        property = "GeographicLatitude", get = geographic_latitude, replicate, changed,
        reflect = property("GeographicLatitude", Variant::Float(41.7333))
    )]
    pub fn set_geographic_latitude(&mut self, degrees: f32) -> Result<(), WorldError> {
        if degrees.is_finite() {
            self.edit(|lighting| lighting.geographic_latitude = degrees.clamp(-90.0, 90.0))?;
        }
        Ok(())
    }

    /// Whether the sun casts shadows.
    #[api(
        property = "GlobalShadows", get = global_shadows, replicate, changed,
        reflect = appearance("GlobalShadows", Variant::Bool(false))
    )]
    pub fn set_global_shadows(&mut self, on: bool) -> Result<(), WorldError> {
        self.edit(|lighting| lighting.global_shadows = on)?;
        Ok(())
    }

    /// Whether parts are outlined.
    #[api(
        property = "Outlines", get = outlines, replicate, changed,
        reflect = appearance("Outlines", Variant::Bool(true))
    )]
    pub fn set_outlines(&mut self, on: bool) -> Result<(), WorldError> {
        self.edit(|lighting| lighting.outlines = on)?;
        Ok(())
    }
}

impl WorldRead<'_> {
    pub fn active_environment(&self) -> Option<super::Handle<super::Instance>> {
        let id = self.world.environment_id()?;
        Some(super::Handle::new(self.world.scene_id(), id))
    }
}

impl WorldEdit<'_> {
    pub fn active_environment(&self) -> Option<super::Handle<super::Instance>> {
        let id = self.world.environment_id()?;
        Some(super::Handle::new(self.world.scene_id(), id))
    }
}

super::engine_enum::engine_enum! {
    ExposureMode = "ExposureMode", crate::enums::EXPOSURE_MODES {
        Manual = 0,
        Automatic = 1,
    }
}

super::engine_enum::engine_enum! {
    Tonemapper = "Tonemapper", crate::enums::TONEMAPPERS {
        Neutral = 0,
        AgX = 1,
        ACES = 2,
        TonyMcMapface = 3,
        None = 4,
    }
}

super::engine_enum::engine_enum! {
    LightingStyle = "LightingStyle", crate::enums::LIGHTING_STYLES {
        Classic = 0,
        Realistic = 1,
    }
}

impl EnvironmentRef<'_> {
    pub fn color_shift_top(&self) -> Color {
        color(self.record().color_shift_top)
    }
    pub fn color_shift_bottom(&self) -> Color {
        color(self.record().color_shift_bottom)
    }
    pub fn shadow_color(&self) -> Color {
        color(self.record().shadow_color)
    }
    pub fn shadow_softness(&self) -> f32 {
        self.record().shadow_softness
    }
    pub fn environment_diffuse_scale(&self) -> f32 {
        self.record().environment_diffuse_scale
    }
    pub fn environment_specular_scale(&self) -> f32 {
        self.record().environment_specular_scale
    }
    pub fn prioritize_lighting_quality(&self) -> bool {
        self.record().prioritize_lighting_quality
    }
    pub fn style(&self) -> LightingStyle {
        use super::EngineEnum;
        LightingStyle::from_value(u32::from(self.record().style)).unwrap_or(LightingStyle::Classic)
    }
    pub fn exposure_compensation(&self) -> f32 {
        self.record().exposure_compensation
    }
    pub fn exposure_mode(&self) -> ExposureMode {
        use super::EngineEnum;
        ExposureMode::from_value(u32::from(self.record().exposure_mode))
            .unwrap_or(ExposureMode::Manual)
    }
    pub fn min_exposure(&self) -> f32 {
        self.record().min_exposure
    }
    pub fn ambient_brightness(&self) -> f32 {
        self.record().ambient_brightness
    }
    pub fn max_exposure(&self) -> f32 {
        self.record().max_exposure
    }
    pub fn adaptation_speed(&self) -> f32 {
        self.record().adaptation_speed
    }
    pub fn tonemapper(&self) -> Tonemapper {
        use super::EngineEnum;
        Tonemapper::from_value(u32::from(self.record().tonemapper)).unwrap_or(Tonemapper::Neutral)
    }
}

fn bounded(value: f32, low: f32, high: f32) -> Option<f32> {
    value.is_finite().then(|| value.clamp(low, high))
}

#[asterune_macros::api(class = "Environment", family = "lighting.exposure", read = EnvironmentRef)]
impl EnvironmentMut<'_> {
    /// The tint the sky adds to surfaces facing up.
    #[api(
        property = "ColorShift_Top", get = color_shift_top, replicate, changed,
        reflect = appearance("ColorShift_Top", Variant::Color([0.0; 3]))
    )]
    pub fn set_color_shift_top(&mut self, tint: crate::world_api::Color) -> Result<(), WorldError> {
        self.edit(|lighting| lighting.color_shift_top = clamped(tint))?;
        Ok(())
    }

    /// The tint the sky adds to surfaces facing down.
    #[api(
        property = "ColorShift_Bottom", get = color_shift_bottom, replicate, changed,
        reflect = appearance("ColorShift_Bottom", Variant::Color([0.0; 3]))
    )]
    pub fn set_color_shift_bottom(
        &mut self,
        tint: crate::world_api::Color,
    ) -> Result<(), WorldError> {
        self.edit(|lighting| lighting.color_shift_bottom = clamped(tint))?;
        Ok(())
    }

    /// The colour of shadows.
    #[api(
        property = "ShadowColor", get = shadow_color, replicate, changed,
        reflect = appearance("ShadowColor", Variant::Color([0.7, 0.7, 0.72]))
    )]
    pub fn set_shadow_color(&mut self, color: crate::world_api::Color) -> Result<(), WorldError> {
        self.edit(|lighting| lighting.shadow_color = clamped(color))?;
        Ok(())
    }

    /// How soft shadows' edges are (0 to 1).
    #[api(
        property = "ShadowSoftness", get = shadow_softness, replicate, changed,
        reflect = appearance("ShadowSoftness", Variant::Float(0.5))
    )]
    pub fn set_shadow_softness(&mut self, softness: f32) -> Result<(), WorldError> {
        if let Some(softness) = bounded(softness, 0.0, 1.0) {
            self.edit(|lighting| lighting.shadow_softness = softness)?;
        }
        Ok(())
    }

    /// How much the sky's diffuse light counts (0 to 1).
    #[api(
        property = "EnvironmentDiffuseScale", get = environment_diffuse_scale, replicate, changed,
        reflect = appearance("EnvironmentDiffuseScale", Variant::Float(1.0))
    )]
    pub fn set_environment_diffuse_scale(&mut self, scale: f32) -> Result<(), WorldError> {
        if let Some(scale) = bounded(scale, 0.0, 1.0) {
            self.edit(|lighting| lighting.environment_diffuse_scale = scale)?;
        }
        Ok(())
    }

    /// How much the sky's reflections count (0 to 1).
    #[api(
        property = "EnvironmentSpecularScale", get = environment_specular_scale, replicate, changed,
        reflect = appearance("EnvironmentSpecularScale", Variant::Float(1.0))
    )]
    pub fn set_environment_specular_scale(&mut self, scale: f32) -> Result<(), WorldError> {
        if let Some(scale) = bounded(scale, 0.0, 1.0) {
            self.edit(|lighting| lighting.environment_specular_scale = scale)?;
        }
        Ok(())
    }

    /// Whether quality wins over speed where they trade.
    #[api(
        property = "PrioritizeLightingQuality", get = prioritize_lighting_quality, replicate, changed,
        reflect = appearance("PrioritizeLightingQuality", Variant::Bool(false))
    )]
    pub fn set_prioritize_lighting_quality(&mut self, quality: bool) -> Result<(), WorldError> {
        self.edit(|lighting| lighting.prioritize_lighting_quality = quality)?;
        Ok(())
    }

    /// How the world is lit.
    #[api(
        property = "Style", get = style, ty = "Enum.LightingStyle", replicate, changed,
        reflect = appearance("Style", Variant::Enum(EnumValue { enum_name: "LightingStyle", value: 0 }))
    )]
    pub fn set_style(&mut self, style: crate::world_api::LightingStyle) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.edit(|lighting| lighting.style = style.value() as u8)?;
        Ok(())
    }

    /// How much brighter or darker the view is exposed, in stops (-5 to 5).
    #[api(
        property = "ExposureCompensation", get = exposure_compensation, replicate, changed,
        reflect = property("ExposureCompensation", Variant::Float(0.0))
    )]
    pub fn set_exposure_compensation(&mut self, stops: f32) -> Result<(), WorldError> {
        if let Some(stops) = bounded(stops, -5.0, 5.0) {
            self.edit(|lighting| lighting.exposure_compensation = stops)?;
        }
        Ok(())
    }

    /// How the camera's exposure is set.
    #[api(
        property = "ExposureMode", get = exposure_mode, ty = "Enum.ExposureMode", replicate, changed,
        reflect = property("ExposureMode", Variant::Enum(EnumValue { enum_name: "ExposureMode", value: 0 }))
    )]
    pub fn set_exposure_mode(
        &mut self,
        mode: crate::world_api::ExposureMode,
    ) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.edit(|lighting| lighting.exposure_mode = mode.value() as u8)?;
        Ok(())
    }

    /// The darkest automatic exposure, in stops (-8 to 8; the brightest
    /// follows it up).
    #[api(
        property = "MinExposure", get = min_exposure, replicate, changed,
        reflect = property("MinExposure", Variant::Float(-2.0))
    )]
    pub fn set_min_exposure(&mut self, stops: f32) -> Result<(), WorldError> {
        if let Some(stops) = bounded(stops, -8.0, 8.0) {
            self.edit(|lighting| {
                lighting.min_exposure = stops;
                lighting.max_exposure = lighting.max_exposure.max(stops);
            })?;
        }
        Ok(())
    }

    /// How bright the ambient light is (0 to 64).
    #[api(
        property = "AmbientBrightness", get = ambient_brightness, replicate, changed,
        reflect = property("AmbientBrightness", Variant::Float(1.0))
    )]
    pub fn set_ambient_brightness(&mut self, brightness: f32) -> Result<(), WorldError> {
        if let Some(brightness) = bounded(brightness, 0.0, 64.0) {
            self.edit(|lighting| lighting.ambient_brightness = brightness)?;
        }
        Ok(())
    }

    /// The brightest automatic exposure, in stops (-8 to 8; the darkest
    /// follows it down).
    #[api(
        property = "MaxExposure", get = max_exposure, replicate, changed,
        reflect = property("MaxExposure", Variant::Float(2.0))
    )]
    pub fn set_max_exposure(&mut self, stops: f32) -> Result<(), WorldError> {
        if let Some(stops) = bounded(stops, -8.0, 8.0) {
            self.edit(|lighting| {
                lighting.max_exposure = stops;
                lighting.min_exposure = lighting.min_exposure.min(stops);
            })?;
        }
        Ok(())
    }

    /// How fast automatic exposure adapts (0.05 to 20).
    #[api(
        property = "AdaptationSpeed", get = adaptation_speed, replicate, changed,
        reflect = property("AdaptationSpeed", Variant::Float(1.5))
    )]
    pub fn set_adaptation_speed(&mut self, speed: f32) -> Result<(), WorldError> {
        if let Some(speed) = bounded(speed, 0.05, 20.0) {
            self.edit(|lighting| lighting.adaptation_speed = speed)?;
        }
        Ok(())
    }

    /// How the frame's light is mapped to the screen.
    #[api(
        property = "Tonemapper", get = tonemapper, ty = "Enum.Tonemapper", replicate, changed,
        reflect = property("Tonemapper", Variant::Enum(EnumValue { enum_name: "Tonemapper", value: 0 }))
    )]
    pub fn set_tonemapper(
        &mut self,
        tonemapper: crate::world_api::Tonemapper,
    ) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.edit(|lighting| lighting.tonemapper = tonemapper.value() as u8)?;
        Ok(())
    }
}

#[asterune_macros::api(class = "Environment", family = "lighting.queries", read = EnvironmentRef)]
impl EnvironmentRef<'_> {
    /// The way to the sun.
    #[api(
        method = "GetSunDirection", returns = "Vector3", parallel = "ReadParallel",
        reflect = method("GetSunDirection")
    )]
    pub fn get_sun_direction(&self) -> Result<glam::Vec3, WorldError> {
        Ok(self.sun())
    }

    /// The way to the moon.
    #[api(
        method = "GetMoonDirection", returns = "Vector3", parallel = "ReadParallel",
        reflect = method("GetMoonDirection")
    )]
    pub fn get_moon_direction(&self) -> Result<glam::Vec3, WorldError> {
        let phase = self
            .world
            .sky_snapshot()
            .map_or(crate::instance::SkyComponent::DEFAULT_MOON_PHASE, |sky| {
                sky.moon_phase
            });
        Ok(crate::world::moon_direction(
            self.sun(),
            self.record().geographic_latitude,
            phase,
        ))
    }

    /// The light that reaches `position` from all around (facing `normal`,
    /// up by default), as its baked or probed lighting has it: the outdoor
    /// ambient where none was captured.
    #[api(
        method = "GetIndirectLight", args = "position, normal", returns = "Color", parallel = "ReadParallel",
        reflect = method("GetIndirectLight")
    )]
    pub fn get_indirect_light(
        &self,
        position: glam::Vec3,
        normal: Option<glam::Vec3>,
    ) -> Result<crate::world_api::Color, WorldError> {
        let normal = normal.unwrap_or(glam::Vec3::Y).normalize_or(glam::Vec3::Y);
        let light = self
            .world
            .indirect_light(position, normal)
            .unwrap_or_else(|| glam::Vec3::from_array(self.record().outdoor_ambient));
        Ok(crate::world_api::Color::from_array(
            light.max(glam::Vec3::ZERO).to_array(),
        ))
    }
}
