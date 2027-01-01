use super::component_view::component_view;
use super::finite;
use super::math::{Color, ColorSequence, NumberSequence};
use super::{Handle, Object, WorldError};
use crate::instance::{
    BeamComponent, ColorSequenceKeypointComponent, NumberSequenceKeypointComponent, TrailComponent,
    constant_color_sequence, constant_number_sequence,
};

component_view!(BeamRef, BeamMut, BeamComponent, "Beam", beam, beam_mut);
component_view!(
    TrailRef,
    TrailMut,
    TrailComponent,
    "Trail",
    trail,
    trail_mut
);

super::engine_enum::engine_enum! {
    TextureMode = "TextureMode", crate::enums::TEXTURE_MODES {
        Stretch = 0,
        Wrap = 1,
        Static = 2,
    }
}

fn attachment(
    world: &crate::world::World,
    id: Option<crate::instance::InstanceId>,
) -> Option<Handle<Object>> {
    let id = id?;
    world.node(id).map(|_| Handle::new(world.scene_id(), id))
}

macro_rules! ribbon {
    ($read:ident, $write:ident, $class:literal, family = $family:literal) => {
        impl $read<'_> {
            pub fn attachment0(&self) -> Option<Handle<Object>> {
                attachment(self.world, self.component.attachment0)
            }
            pub fn attachment1(&self) -> Option<Handle<Object>> {
                attachment(self.world, self.component.attachment1)
            }
            pub fn enabled(&self) -> bool {
                self.component.enabled
            }
            pub fn color(&self) -> Color {
                Color::from_array(self.component.color)
            }
            pub fn color_sequence(&self) -> ColorSequence {
                if self.component.color_sequence.is_empty() {
                    constant_color_sequence(self.component.color)
                } else {
                    self.component.color_sequence.clone()
                }
            }
            pub fn transparency(&self) -> f32 {
                self.component.transparency
            }
            pub fn transparency_sequence(&self) -> NumberSequence {
                if self.component.transparency_sequence.is_empty() {
                    constant_number_sequence(self.component.transparency)
                } else {
                    self.component.transparency_sequence.clone()
                }
            }
            pub fn brightness(&self) -> f32 {
                self.component.brightness
            }
            pub fn light_emission(&self) -> f32 {
                self.component.light_emission
            }
            pub fn light_influence(&self) -> f32 {
                self.component.light_influence
            }
            pub fn face_camera(&self) -> bool {
                self.component.face_camera
            }
            pub fn texture(&self) -> String {
                self.component.texture.clone()
            }
            pub fn texture_length(&self) -> f32 {
                self.component.texture_length
            }
            pub fn texture_mode(&self) -> TextureMode {
                TextureMode::from_value_or_stretch(self.component.texture_mode)
            }
        }

        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $write<'_> {
            /// The attachment its first end is at (an Attachment, or none).
            #[api(
                property = "Attachment0", get = attachment0, replicate, changed,
                reflect = property("Attachment0", Variant::Instance(None))
            )]
            pub fn set_attachment0(&mut self, attachment: Option<Handle<Object>>) -> Result<(), WorldError> {
                self.set("Attachment0", attachment.map(Handle::id), |ribbon| &mut ribbon.attachment0)
            }

            /// The attachment its other end is at (an Attachment, or none).
            #[api(
                property = "Attachment1", get = attachment1, replicate, changed,
                reflect = property("Attachment1", Variant::Instance(None))
            )]
            pub fn set_attachment1(&mut self, attachment: Option<Handle<Object>>) -> Result<(), WorldError> {
                self.set("Attachment1", attachment.map(Handle::id), |ribbon| &mut ribbon.attachment1)
            }

            /// Whether it is drawn.
            #[api(
                property = "Enabled", get = enabled, replicate, changed,
                reflect = property("Enabled", Variant::Bool(true))
            )]
            pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
                self.set("Enabled", enabled, |ribbon| &mut ribbon.enabled)
            }

            /// Its colour; a colour sequence it was given still colours it
            /// along its length.
            #[api(
                property = "Color", get = color, replicate, changed,
                reflect = appearance("Color", Variant::Color([1.0; 3]))
            )]
            pub fn set_color(&mut self, color: Color) -> Result<(), WorldError> {
                self.set("Color", color.to_array(), |ribbon| &mut ribbon.color)
            }

            /// Its colour along its length; [`Self::set_color`]'s colour
            /// becomes its first.
            #[api(
                property = "ColorSequence", get = color_sequence, replicate, changed,
                reflect = appearance("ColorSequence", Variant::ColorSequence(Vec::new()))
            )]
            pub fn set_color_sequence(&mut self, sequence: ColorSequence) -> Result<(), WorldError> {
                let first: Option<&ColorSequenceKeypointComponent> = sequence.first();
                if let Some(first) = first.map(|key| key.value) {
                    self.set("Color", first, |ribbon| &mut ribbon.color)?;
                }
                self.set("ColorSequence", sequence, |ribbon| &mut ribbon.color_sequence)
            }

            /// How see-through it is (kept between 0 and 1).
            #[api(
                property = "Transparency", get = transparency, replicate, changed,
                reflect = appearance("Transparency", Variant::Float(0.0))
            )]
            pub fn set_transparency(&mut self, transparency: f32) -> Result<(), WorldError> {
                let transparency = finite("Transparency", transparency)?.clamp(0.0, 1.0);
                self.set("Transparency", transparency, |ribbon| &mut ribbon.transparency)
            }

            /// How see-through it is along its length; its first value (kept
            /// between 0 and 1) becomes [`Self::set_transparency`]'s.
            #[api(
                property = "TransparencySequence", get = transparency_sequence, replicate, changed,
                reflect = appearance("TransparencySequence", Variant::NumberSequence(Vec::new()))
            )]
            pub fn set_transparency_sequence(&mut self, sequence: NumberSequence) -> Result<(), WorldError> {
                let first: Option<&NumberSequenceKeypointComponent> = sequence.first();
                if let Some(first) = first.map(|key| key.value.clamp(0.0, 1.0)) {
                    self.set("Transparency", first, |ribbon| &mut ribbon.transparency)?;
                }
                self.set("TransparencySequence", sequence, |ribbon| {
                    &mut ribbon.transparency_sequence
                })
            }

            /// How bright it is drawn (at least 0).
            #[api(
                property = "Brightness", get = brightness, replicate, changed,
                reflect = appearance("Brightness", Variant::Float(1.0))
            )]
            pub fn set_brightness(&mut self, brightness: f32) -> Result<(), WorldError> {
                let brightness = finite("Brightness", brightness)?.max(0.0);
                self.set("Brightness", brightness, |ribbon| &mut ribbon.brightness)
            }

            /// How much it adds its light to what is behind it, 0 to 1.
            #[api(
                property = "LightEmission", get = light_emission, replicate, changed,
                reflect = appearance("LightEmission", Variant::Float(0.0))
            )]
            pub fn set_light_emission(&mut self, emission: f32) -> Result<(), WorldError> {
                let emission = finite("LightEmission", emission)?.clamp(0.0, 1.0);
                self.set("LightEmission", emission, |ribbon| &mut ribbon.light_emission)
            }

            /// How much the scene's light colours it, 0 to 1.
            #[api(
                property = "LightInfluence", get = light_influence, replicate, changed,
                reflect = appearance("LightInfluence", Variant::Float(0.0))
            )]
            pub fn set_light_influence(&mut self, influence: f32) -> Result<(), WorldError> {
                let influence = finite("LightInfluence", influence)?.clamp(0.0, 1.0);
                self.set("LightInfluence", influence, |ribbon| &mut ribbon.light_influence)
            }

            /// Whether it turns to face the camera.
            #[api(
                property = "FaceCamera", get = face_camera, replicate, changed,
                reflect = property("FaceCamera", Variant::Bool(false))
            )]
            pub fn set_face_camera(&mut self, face: bool) -> Result<(), WorldError> {
                self.set("FaceCamera", face, |ribbon| &mut ribbon.face_camera)
            }

            /// Its texture (an asset ID).
            #[api(
                property = "Texture", get = texture, ty = "Content", replicate, changed,
                reflect = appearance("Texture", Variant::ContentId(String::new()))
            )]
            pub fn set_texture(&mut self, texture: String) -> Result<(), WorldError> {
                self.set("Texture", texture, |ribbon| &mut ribbon.texture)
            }

            /// How long one repeat of its texture is, in metres (at least a
            /// millimetre).
            #[api(
                property = "TextureLength", get = texture_length, replicate, changed,
                reflect = appearance("TextureLength", Variant::Float(1.0))
            )]
            pub fn set_texture_length(&mut self, length: f32) -> Result<(), WorldError> {
                let length = finite("TextureLength", length)?.max(0.001);
                self.set("TextureLength", length, |ribbon| &mut ribbon.texture_length)
            }

            /// How its texture covers its length.
            #[api(
                property = "TextureMode", get = texture_mode, ty = "Enum.TextureMode", replicate, changed,
                reflect = appearance("TextureMode", Variant::Enum(EnumValue { enum_name: "TextureMode", value: 0 }))
            )]
            pub fn set_texture_mode(&mut self, mode: TextureMode) -> Result<(), WorldError> {
                use super::EngineEnum;
                self.set("TextureMode", mode.value() as u8, |ribbon| &mut ribbon.texture_mode)
            }
        }
    };
}

impl TextureMode {
    fn from_value_or_stretch(stored: u8) -> Self {
        use super::EngineEnum;
        Self::from_value(u32::from(stored)).unwrap_or(Self::Stretch)
    }
}

ribbon!(BeamRef, BeamMut, "Beam", family = "beam.ribbon");
ribbon!(TrailRef, TrailMut, "Trail", family = "trail.ribbon");

impl BeamRef<'_> {
    pub fn width0(&self) -> f32 {
        self.component.width0
    }
    pub fn width1(&self) -> f32 {
        self.component.width1
    }
    pub fn curve_size0(&self) -> f32 {
        self.component.curve_size0
    }
    pub fn curve_size1(&self) -> f32 {
        self.component.curve_size1
    }
    pub fn segments(&self) -> u32 {
        self.component.segments
    }
    pub fn z_offset(&self) -> f32 {
        self.component.z_offset
    }
    pub fn curve(&self) -> Option<Handle<Object>> {
        attachment(self.world, self.component.curve)
    }
    pub fn texture_speed(&self) -> f32 {
        self.component.texture_speed
    }
}

#[asterune_macros::api(class = "Beam", family = "beam.shape", read = BeamRef)]
impl BeamMut<'_> {
    /// How wide it is at its first end, in metres (at least 0).
    #[api(
        property = "Width0", get = width0, replicate, changed,
        reflect = property("Width0", Variant::Float(0.25))
    )]
    pub fn set_width0(&mut self, width: f32) -> Result<(), WorldError> {
        self.set("Width0", width.max(0.0), |beam| &mut beam.width0)
    }

    /// How wide it is at its other end, in metres (at least 0).
    #[api(
        property = "Width1", get = width1, replicate, changed,
        reflect = property("Width1", Variant::Float(0.25))
    )]
    pub fn set_width1(&mut self, width: f32) -> Result<(), WorldError> {
        self.set("Width1", width.max(0.0), |beam| &mut beam.width1)
    }

    /// How far its curve bulges out of its first end, in metres along the
    /// attachment's axis.
    #[api(
        property = "CurveSize0", get = curve_size0, replicate, changed,
        reflect = property("CurveSize0", Variant::Float(0.0))
    )]
    pub fn set_curve_size0(&mut self, size: f32) -> Result<(), WorldError> {
        let size = finite("CurveSize0", size)?;
        self.set("CurveSize0", size, |beam| &mut beam.curve_size0)
    }

    /// How far its curve bulges out of its other end, in metres along the
    /// attachment's axis.
    #[api(
        property = "CurveSize1", get = curve_size1, replicate, changed,
        reflect = property("CurveSize1", Variant::Float(0.0))
    )]
    pub fn set_curve_size1(&mut self, size: f32) -> Result<(), WorldError> {
        let size = finite("CurveSize1", size)?;
        self.set("CurveSize1", size, |beam| &mut beam.curve_size1)
    }

    /// How many straight pieces its curve is drawn with (rounded, 1 to
    /// 1000; 10 when not a number).
    #[api(
        property = "Segments", get = segments, replicate, changed,
        reflect = property("Segments", Variant::Int(10))
    )]
    pub fn set_segments(&mut self, segments: f64) -> Result<(), WorldError> {
        let segments = if segments.is_finite() {
            segments.round().clamp(1.0, 1000.0) as u32
        } else {
            10
        };
        self.set("Segments", segments, |beam| &mut beam.segments)
    }

    /// How far it is drawn towards the camera, in metres.
    #[api(
        property = "ZOffset", get = z_offset, replicate, changed,
        reflect = property("ZOffset", Variant::Float(0.0))
    )]
    pub fn set_z_offset(&mut self, offset: f32) -> Result<(), WorldError> {
        let offset = finite("ZOffset", offset)?;
        self.set("ZOffset", offset, |beam| &mut beam.z_offset)
    }

    /// The Object whose Curve it runs along (its width times the Curve's
    /// Scale), instead of from Attachment0 to Attachment1.
    #[api(
        property = "Curve", get = curve, replicate, changed,
        reflect = property("Curve", Variant::Instance(None))
    )]
    pub fn set_curve(&mut self, curve: Option<Handle<Object>>) -> Result<(), WorldError> {
        self.set("Curve", curve.map(Handle::id), |beam| &mut beam.curve)
    }

    /// How fast its texture scrolls along it, in repeats a second.
    #[api(
        property = "TextureSpeed", get = texture_speed, replicate, changed,
        reflect = property("TextureSpeed", Variant::Float(0.0))
    )]
    pub fn set_texture_speed(&mut self, speed: f32) -> Result<(), WorldError> {
        let speed = finite("TextureSpeed", speed)?;
        self.set("TextureSpeed", speed, |beam| &mut beam.texture_speed)
    }
}

impl TrailRef<'_> {
    pub fn lifetime(&self) -> f32 {
        self.component.lifetime
    }
    pub fn min_length(&self) -> f32 {
        self.component.min_length
    }
    pub fn max_length(&self) -> f32 {
        self.component.max_length
    }
    pub fn width_scale(&self) -> NumberSequence {
        self.component.width_scale.clone()
    }
}

#[asterune_macros::api(class = "Trail", family = "trail.shape", read = TrailRef)]
impl TrailMut<'_> {
    /// How long a point of the trail lasts, in seconds (at least 0).
    #[api(
        property = "Lifetime", get = lifetime, replicate, changed,
        reflect = property("Lifetime", Variant::Float(2.0))
    )]
    pub fn set_lifetime(&mut self, lifetime: f32) -> Result<(), WorldError> {
        self.set("Lifetime", lifetime.max(0.0), |trail| &mut trail.lifetime)
    }

    /// How far its attachments move before it adds a point, in metres (at
    /// least 0).
    #[api(
        property = "MinLength", get = min_length, replicate, changed,
        reflect = property("MinLength", Variant::Float(0.028))
    )]
    pub fn set_min_length(&mut self, length: f32) -> Result<(), WorldError> {
        self.set("MinLength", length.max(0.0), |trail| &mut trail.min_length)
    }

    /// The longest it grows, in metres, newest end kept (0: no limit; at
    /// least 0).
    #[api(
        property = "MaxLength", get = max_length, replicate, changed,
        reflect = property("MaxLength", Variant::Float(0.0))
    )]
    pub fn set_max_length(&mut self, length: f32) -> Result<(), WorldError> {
        let length = finite("MaxLength", length)?.max(0.0);
        self.set("MaxLength", length, |trail| &mut trail.max_length)
    }

    /// Its width along its length, as a share of the attachments' distance.
    #[api(
        property = "WidthScale", get = width_scale, replicate, changed,
        reflect = appearance("WidthScale", Variant::NumberSequence(Vec::new()))
    )]
    pub fn set_width_scale(&mut self, scale: NumberSequence) -> Result<(), WorldError> {
        self.set("WidthScale", scale, |trail| &mut trail.width_scale)
    }
}
