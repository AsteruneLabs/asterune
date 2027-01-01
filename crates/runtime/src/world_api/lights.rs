use super::component_view::component_view;
use super::finite;
use super::math::Color;
use super::particles::NormalId;
use super::{Class, Handle, WorldEdit, WorldError, WorldRead};
use crate::instance::LightComponent;

component_view!(LightRef, LightMut, LightComponent, "Light");

super::engine_enum::engine_enum! {
    LightRenderLayer = "LightRenderLayer", crate::enums::LIGHT_RENDER_LAYERS {
        Both = 0,
        World = 1,
        Viewmodel = 2,
    }
}

impl LightRef<'_> {
    pub fn brightness(&self) -> f32 {
        self.component.brightness
    }

    pub fn range(&self) -> f32 {
        self.component.range
    }

    pub fn color(&self) -> Color {
        let [r, g, b] = self.component.color;
        Color::new(r, g, b)
    }

    pub fn shadows(&self) -> bool {
        self.component.shadows
    }
}

#[asterune_macros::api(class = "Light", family = "light.output", read = LightRef)]
impl LightMut<'_> {
    /// How bright it shines (at least 0).
    #[api(
        property = "Brightness", get = brightness, replicate, changed,
        reflect = property("Brightness", Variant::Float(1.0))
    )]
    pub fn set_brightness(&mut self, brightness: f32) -> Result<(), WorldError> {
        self.set("Brightness", brightness.max(0.0), |light| {
            &mut light.brightness
        })
    }

    /// How far it reaches, in metres (at least 0).
    #[api(
        property = "Range", get = range, replicate, changed,
        reflect = property("Range", Variant::Float(2.0))
    )]
    pub fn set_range(&mut self, metres: f32) -> Result<(), WorldError> {
        self.set("Range", metres.max(0.0), |light| &mut light.range)
    }

    /// The light's colour.
    #[api(
        property = "Color", get = color, replicate, changed,
        reflect = appearance("Color", Variant::Color([1.0; 3]))
    )]
    pub fn set_color(&mut self, color: Color) -> Result<(), WorldError> {
        self.set("Color", color.to_array(), |light| &mut light.color)
    }

    /// Whether it casts shadows.
    #[api(
        property = "Shadows", get = shadows, replicate, changed,
        reflect = property("Shadows", Variant::Bool(false))
    )]
    pub fn set_shadows(&mut self, shadows: bool) -> Result<(), WorldError> {
        self.set("Shadows", shadows, |light| &mut light.shadows)
    }
}

impl LightRef<'_> {
    pub fn enabled(&self) -> bool {
        self.component.enabled
    }
    pub fn face(&self) -> NormalId {
        use super::EngineEnum;
        NormalId::from_value(u32::from(self.component.face)).unwrap_or(NormalId::Front)
    }
    pub fn temperature(&self) -> f32 {
        self.component.temperature
    }
    pub fn source_radius(&self) -> f32 {
        self.component.source_radius
    }
    pub fn render_layer(&self) -> LightRenderLayer {
        use super::EngineEnum;
        LightRenderLayer::from_value(u32::from(self.component.render_layer))
            .unwrap_or(LightRenderLayer::Both)
    }
    pub fn texture(&self) -> String {
        self.component.texture.clone()
    }
    pub fn ies_profile(&self) -> String {
        self.component.ies_profile.clone()
    }
    pub fn volumetric(&self) -> bool {
        self.component.volumetric
    }
    pub fn volumetric_intensity(&self) -> f32 {
        self.component.volumetric_intensity
    }
    pub fn contact_shadows(&self) -> bool {
        self.component.contact_shadows
    }
    pub fn angle(&self) -> f32 {
        self.component.angle
    }
    pub fn width(&self) -> f32 {
        self.component.width
    }
    pub fn height(&self) -> f32 {
        self.component.height
    }
    pub fn two_sided(&self) -> bool {
        self.component.two_sided
    }
}

#[asterune_macros::api(class = "Light", family = "light.emission", read = LightRef)]
impl LightMut<'_> {
    /// Whether it shines.
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(true))
    )]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set("Enabled", enabled, |light| &mut light.enabled)
    }

    /// The face of its part it shines from.
    #[api(
        property = "Face", get = face, ty = "Enum.NormalId", replicate, changed,
        reflect = property("Face", Variant::Enum(EnumValue { enum_name: "NormalId", value: 5 }))
    )]
    pub fn set_face(&mut self, face: NormalId) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.set("Face", face.value() as u8, |light| &mut light.face)
    }

    /// Its colour temperature, in kelvin (1000 to 15000; 6500 is white).
    #[api(
        property = "Temperature", get = temperature, replicate, changed,
        reflect = appearance("Temperature", Variant::Float(f64::from(crate::instance::LightComponent::NEUTRAL_TEMPERATURE)))
    )]
    pub fn set_temperature(&mut self, kelvin: f32) -> Result<(), WorldError> {
        let kelvin = finite("Temperature", kelvin)?.clamp(1000.0, 15_000.0);
        self.set("Temperature", kelvin, |light| &mut light.temperature)
    }

    /// The radius of the sphere it shines from, in metres (0 to 16;
    /// larger gives softer shadows).
    #[api(
        property = "SourceRadius", get = source_radius, replicate, changed,
        reflect = appearance("SourceRadius", Variant::Float(0.07))
    )]
    pub fn set_source_radius(&mut self, radius: f32) -> Result<(), WorldError> {
        let radius = finite("SourceRadius", radius)?.clamp(0.0, 16.0);
        self.set("SourceRadius", radius, |light| &mut light.source_radius)
    }

    /// Whether it lights the fog it passes through.
    #[api(
        property = "Volumetric", get = volumetric, replicate, changed,
        reflect = appearance("Volumetric", Variant::Bool(false))
    )]
    pub fn set_volumetric(&mut self, volumetric: bool) -> Result<(), WorldError> {
        self.set("Volumetric", volumetric, |light| &mut light.volumetric)
    }

    /// How strongly fog scatters it while it is volumetric (0 to 64; 1 as
    /// lit).
    #[api(
        property = "VolumetricIntensity", get = volumetric_intensity, replicate, changed,
        reflect = appearance("VolumetricIntensity", Variant::Float(1.0))
    )]
    pub fn set_volumetric_intensity(&mut self, intensity: f32) -> Result<(), WorldError> {
        let intensity = finite("VolumetricIntensity", intensity)?.clamp(0.0, 64.0);
        self.set("VolumetricIntensity", intensity, |light| {
            &mut light.volumetric_intensity
        })
    }

    /// Whether it casts short screen-space shadows from fine detail.
    #[api(
        property = "ContactShadows", get = contact_shadows, replicate, changed,
        reflect = appearance("ContactShadows", Variant::Bool(false))
    )]
    pub fn set_contact_shadows(&mut self, contact: bool) -> Result<(), WorldError> {
        self.set("ContactShadows", contact, |light| {
            &mut light.contact_shadows
        })
    }

    /// A picture it projects (an asset ID).
    #[api(
        property = "Texture", get = texture, ty = "Content", replicate, changed,
        reflect = appearance("Texture", Variant::ContentId(String::new()))
    )]
    pub fn set_texture(&mut self, texture: String) -> Result<(), WorldError> {
        self.set("Texture", texture, |light| &mut light.texture)
    }

    /// The IES profile shaping how its light falls off (an asset ID).
    #[api(
        property = "IesProfile", get = ies_profile, ty = "Content", replicate, changed,
        reflect = appearance("IesProfile", Variant::ContentId(String::new()))
    )]
    pub fn set_ies_profile(&mut self, profile: String) -> Result<(), WorldError> {
        self.set("IesProfile", profile, |light| &mut light.ies_profile)
    }

    /// Which pictures it lights.
    #[api(
        property = "RenderLayer", get = render_layer, ty = "Enum.LightRenderLayer", replicate, changed,
        reflect = property("RenderLayer", Variant::Enum(EnumValue { enum_name: "LightRenderLayer", value: 0 }))
    )]
    pub fn set_render_layer(&mut self, layer: LightRenderLayer) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.set("RenderLayer", layer.value() as u8, |light| {
            &mut light.render_layer
        })
    }
}

#[asterune_macros::api(class = "SpotLight", family = "spot_light.cone", read = LightRef)]
impl LightMut<'_> {
    /// How wide its cone is, in degrees (at least 0).
    #[api(
        property = "Angle", get = angle, replicate, changed,
        reflect = property("Angle", Variant::Float(90.0))
    )]
    pub fn set_angle(&mut self, degrees: f32) -> Result<(), WorldError> {
        self.set("Angle", degrees.max(0.0), |light| &mut light.angle)
    }
}

#[asterune_macros::api(class = "AreaLight", family = "area_light.shape", read = LightRef)]
impl LightMut<'_> {
    /// How wide its rectangle is, in metres (0.0025 to 150).
    #[api(
        property = "Width", get = width, replicate, changed,
        reflect = appearance("Width", Variant::Float(1.0))
    )]
    pub fn set_width(&mut self, width: f32) -> Result<(), WorldError> {
        let width = finite("Width", width)?.clamp(0.0025, 150.0);
        self.set("Width", width, |light| &mut light.width)
    }

    /// How tall its rectangle is, in metres (0.0025 to 150).
    #[api(
        property = "Height", get = height, replicate, changed,
        reflect = appearance("Height", Variant::Float(1.0))
    )]
    pub fn set_height(&mut self, height: f32) -> Result<(), WorldError> {
        let height = finite("Height", height)?.clamp(0.0025, 150.0);
        self.set("Height", height, |light| &mut light.height)
    }

    /// Whether its rectangle shines from both sides.
    #[api(
        property = "TwoSided", get = two_sided, replicate, changed,
        reflect = property("TwoSided", Variant::Bool(false))
    )]
    pub fn set_two_sided(&mut self, two_sided: bool) -> Result<(), WorldError> {
        self.set("TwoSided", two_sided, |light| &mut light.two_sided)
    }
}

impl WorldRead<'_> {
    pub fn light<T: Class>(&self, light: Handle<T>) -> Result<LightRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, light)?;
        LightRef::of(self.world, id)
    }
}

impl WorldEdit<'_> {
    pub fn light_mut<T: Class>(&mut self, light: Handle<T>) -> Result<LightMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, light)?;
        LightRef::of(self.world, id)?;
        Ok(LightMut::unchecked(self.world, id))
    }
}
