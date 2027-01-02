use super::component_view::component_view;
use super::{EngineEnum, WorldError};
use crate::instance::{ClassId, InstanceId, PhysicsSettingsComponent};
use crate::world::World;

fn service(world: &World, id: InstanceId, class: ClassId) -> Result<(), WorldError> {
    match world.node(id) {
        Some(node) if node.class == class => Ok(()),
        _ => Err(super::component_view::wrong(world, id, class.name())),
    }
}

macro_rules! service_view {
    ($read:ident, $write:ident, $class:ident) => {
        #[doc = concat!("Read-only access to ", stringify!($class), ".")]
        #[derive(Clone, Copy)]
        pub struct $read<'w> {
            #[allow(dead_code)]
            world: &'w World,
        }

        impl<'w> $read<'w> {
            #[doc(hidden)]
            pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
                service(world, id, ClassId::$class)?;
                Ok(Self { world })
            }
        }

        #[doc = concat!("Mutable access to ", stringify!($class), ".")]
        pub struct $write<'w> {
            #[allow(dead_code)]
            world: &'w mut World,
            #[allow(dead_code)]
            id: InstanceId,
        }

        impl<'w> $write<'w> {
            #[allow(dead_code)]
            #[doc(hidden)]
            pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
                Self { world, id }
            }

            #[allow(dead_code)]
            fn check(&self) -> Result<(), WorldError> {
                service(self.world, self.id, ClassId::$class)
            }
        }
    };
}

service_view!(GraphicsRef, GraphicsMut, Graphics);
service_view!(HttpRef, HttpMut, Http);
service_view!(TweensRef, TweensMut, Tweens);
service_view!(TagsRef, TagsMut, Tags);
service_view!(TextRef, TextMut, Text);

super::engine_enum::engine_enum! {
    GraphicsQuality = "GraphicsQuality", crate::enums::GRAPHICS_QUALITIES {
        Low = 0,
        Medium = 1,
        High = 2,
        Ultra = 3,
    }
}

super::engine_enum::engine_enum! {
    AntiAliasingMethod = "AntiAliasing", crate::enums::ANTI_ALIASING_METHODS {
        Off = 0,
        FXAA = 1,
        Multisample = 2,
        Temporal = 3,
    }
}

super::engine_enum::engine_enum! {
    EasingStyle = "EasingStyle", crate::enums::EASING_STYLES {
        Linear = 0,
        Sine = 1,
        Back = 2,
        Quad = 3,
        Quart = 4,
        Quint = 5,
        Bounce = 6,
        Elastic = 7,
        Spring = 8,
        SpringBouncy = 9,
    }
}

super::engine_enum::engine_enum! {
    EasingDirection = "EasingDirection", crate::enums::EASING_DIRECTIONS {
        In = 0,
        Out = 1,
        InOut = 2,
    }
}

impl GraphicsRef<'_> {
    pub fn quality_level(&self) -> GraphicsQuality {
        GraphicsQuality::from_value(u32::from(self.world.client_graphics().quality))
            .unwrap_or(GraphicsQuality::Ultra)
    }
    pub fn anti_aliasing(&self) -> AntiAliasingMethod {
        AntiAliasingMethod::from_value(u32::from(self.world.client_graphics().anti_aliasing))
            .unwrap_or(AntiAliasingMethod::Temporal)
    }
}

pub const GRAPHICS_SETTINGS: [&str; 18] = [
    "quality",
    "vsync",
    "frameCap",
    "antiAliasing",
    "renderScale",
    "dynamicResolution",
    "cloudQuality",
    "rayTracing",
    "reflectionQuality",
    "shadows",
    "ambientOcclusion",
    "indirectLight",
    "globalIllumination",
    "volumetricFog",
    "glow",
    "msaaSamples",
    "vsyncMode",
    "upscaler",
];

const GRAPHICS_CHOICES: [(&str, &[&str]); 9] = [
    ("shadows", &["auto", "on", "off"]),
    ("ambientOcclusion", &["auto", "on", "off"]),
    ("indirectLight", &["auto", "on", "off"]),
    ("globalIllumination", &["auto", "on", "off"]),
    ("volumetricFog", &["auto", "on", "off"]),
    ("glow", &["auto", "on", "off"]),
    ("msaaSamples", &["auto", "2", "4", "8"]),
    ("vsyncMode", &["fifo", "adaptive", "mailbox"]),
    ("upscaler", &["auto", "temporal", "spatial"]),
];

impl GraphicsRef<'_> {
    fn stored(&self, name: &str) -> Option<&serde_json::Value> {
        self.world.client_settings().get(name)
    }

    pub fn vsync(&self) -> bool {
        self.stored("vsync")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
    }

    pub fn frame_cap(&self) -> f64 {
        self.stored("frameCap")
            .and_then(serde_json::Value::as_str)
            .and_then(|cap| cap.parse::<f64>().ok())
            .unwrap_or(0.0)
    }

    pub fn render_scale(&self) -> f64 {
        self.stored("renderScale")
            .and_then(serde_json::Value::as_str)
            .and_then(|percent| percent.parse::<f64>().ok())
            .map_or(0.0, |percent| percent / 100.0)
    }

    fn choice(&self, name: &str, fallback: &str) -> String {
        self.stored(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or(fallback)
            .to_owned()
    }

    pub fn shadows(&self) -> String {
        self.choice("shadows", "auto")
    }
    pub fn ambient_occlusion(&self) -> String {
        self.choice("ambientOcclusion", "auto")
    }
    pub fn indirect_light(&self) -> String {
        self.choice("indirectLight", "auto")
    }
    pub fn global_illumination(&self) -> String {
        self.choice("globalIllumination", "auto")
    }
    pub fn volumetric_fog(&self) -> String {
        self.choice("volumetricFog", "auto")
    }
    pub fn glow(&self) -> String {
        self.choice("glow", "auto")
    }
    pub fn vsync_mode(&self) -> String {
        self.choice("vsyncMode", "fifo")
    }
    pub fn upscaler(&self) -> String {
        self.choice("upscaler", "auto")
    }
    pub fn msaa_samples(&self) -> f64 {
        self.choice("msaaSamples", "auto")
            .parse::<f64>()
            .unwrap_or(0.0)
    }

    pub fn settings(&self) -> serde_json::Map<String, serde_json::Value> {
        GRAPHICS_SETTINGS
            .iter()
            .filter_map(|name| Some(((*name).to_owned(), self.stored(name)?.clone())))
            .collect()
    }
}

#[asterune_macros::api(class = "Graphics", family = "graphics_service.quality", read = GraphicsRef)]
impl GraphicsMut<'_> {
    /// How much the client draws.
    #[api(property = "QualityLevel", get = quality_level, ty = "Enum.GraphicsQuality")]
    pub fn set_quality_level(
        &mut self,
        quality: crate::world_api::GraphicsQuality,
    ) -> Result<(), WorldError> {
        let name = match quality {
            GraphicsQuality::Low => "low",
            GraphicsQuality::Medium => "medium",
            GraphicsQuality::High => "high",
            GraphicsQuality::Ultra => "ultra",
        };
        self.set_setting(
            "quality",
            crate::session::CoreSettingValue::Text(name.into()),
        )
    }

    /// How the client smooths edges (what is in force when read).
    #[api(property = "AntiAliasing", get = anti_aliasing, ty = "Enum.AntiAliasing")]
    pub fn set_anti_aliasing(
        &mut self,
        method: crate::world_api::AntiAliasingMethod,
    ) -> Result<(), WorldError> {
        let name = match method {
            AntiAliasingMethod::Off => "off",
            AntiAliasingMethod::FXAA => "fxaa",
            AntiAliasingMethod::Multisample => "msaa",
            AntiAliasingMethod::Temporal => "taa",
        };
        self.set_setting(
            "antiAliasing",
            crate::session::CoreSettingValue::Text(name.into()),
        )
    }

    /// Whether frames wait for the display.
    #[api(property = "VSync", get = vsync)]
    pub fn set_vsync(&mut self, on: bool) -> Result<(), WorldError> {
        self.set_setting("vsync", crate::session::CoreSettingValue::Bool(on))
    }

    /// The most frames a second (10 or more), or 0 for no cap.
    #[api(property = "FrameCap", get = frame_cap)]
    pub fn set_frame_cap(&mut self, cap: f64) -> Result<(), WorldError> {
        let text = if cap <= 0.0 {
            "none".to_owned()
        } else if cap.is_finite() && cap >= 10.0 {
            format!("{}", cap.round() as u32)
        } else {
            return Err(WorldError::Refused {
                operation: "Graphics.FrameCap",
                reason: format!("a frame cap is 10 or more, or 0 for none; got {cap}"),
            });
        };
        self.set_setting("frameCap", crate::session::CoreSettingValue::Text(text))
    }

    /// The share of the window's pixels drawn (0.25 to 1), or 0 to let the
    /// quality level choose.
    #[api(property = "RenderScale", get = render_scale)]
    pub fn set_render_scale(&mut self, scale: f64) -> Result<(), WorldError> {
        let text = if scale <= 0.0 {
            "auto".to_owned()
        } else if scale.is_finite() && (0.25..=1.0).contains(&scale) {
            format!("{}", (scale * 100.0).round() as u32)
        } else {
            return Err(WorldError::Refused {
                operation: "Graphics.RenderScale",
                reason: format!(
                    "a render scale is from 0.25 to 1, or 0 for the quality's; got {scale}"
                ),
            });
        };
        self.set_setting("renderScale", crate::session::CoreSettingValue::Text(text))
    }

    /// Sun and light shadows: "on", "off", or "auto" for the quality's.
    #[api(property = "Shadows", get = shadows)]
    pub fn set_shadows(&mut self, value: String) -> Result<(), WorldError> {
        self.set_choice("shadows", value)
    }

    /// Ambient occlusion: "on", "off", or "auto" for the quality's.
    #[api(property = "AmbientOcclusion", get = ambient_occlusion)]
    pub fn set_ambient_occlusion(&mut self, value: String) -> Result<(), WorldError> {
        self.set_choice("ambientOcclusion", value)
    }

    /// Screen-space indirect light (a coloured bounce off what is on
    /// screen; Realistic lighting): "on", "off", or "auto".
    #[api(property = "IndirectLight", get = indirect_light)]
    pub fn set_indirect_light(&mut self, value: String) -> Result<(), WorldError> {
        self.set_choice("indirectLight", value)
    }

    /// Dynamic global illumination (Realistic lighting): "on", "off", or
    /// "auto".
    #[api(property = "GlobalIllumination", get = global_illumination)]
    pub fn set_global_illumination(&mut self, value: String) -> Result<(), WorldError> {
        self.set_choice("globalIllumination", value)
    }

    /// Volumetric fog (FogVolumes, lamps' shafts): "on", "off", or "auto".
    #[api(property = "VolumetricFog", get = volumetric_fog)]
    pub fn set_volumetric_fog(&mut self, value: String) -> Result<(), WorldError> {
        self.set_choice("volumetricFog", value)
    }

    /// Glow round bright and neon surfaces: "on", "off", or "auto".
    #[api(property = "Glow", get = glow)]
    pub fn set_glow(&mut self, value: String) -> Result<(), WorldError> {
        self.set_choice("glow", value)
    }

    /// Samples a multisampled scene takes (2, 4 or 8; fewer where the GPU
    /// cannot), or 0 for the quality's. A change remakes the renderer: a
    /// brief hitch.
    #[api(property = "MsaaSamples", get = msaa_samples)]
    pub fn set_msaa_samples(&mut self, samples: f64) -> Result<(), WorldError> {
        let text = if samples <= 0.0 {
            "auto".to_owned()
        } else {
            format!("{}", samples.round() as u32)
        };
        self.set_choice("msaaSamples", text)
    }

    /// How frames wait for the display while VSync is on: "fifo",
    /// "adaptive" (a late frame tears rather than waits) or "mailbox" (the
    /// newest frame waits; where the display offers it).
    #[api(property = "VSyncMode", get = vsync_mode)]
    pub fn set_vsync_mode(&mut self, value: String) -> Result<(), WorldError> {
        self.set_choice("vsyncMode", value)
    }

    /// What scales the world up when RenderScale is under 1: "temporal"
    /// (with TAA), "spatial" (a frame at a time, with SMAA for TAA), or
    /// "auto" for the anti-aliasing's own.
    #[api(property = "Upscaler", get = upscaler)]
    pub fn set_upscaler(&mut self, value: String) -> Result<(), WorldError> {
        self.set_choice("upscaler", value)
    }
}

impl GraphicsMut<'_> {
    fn set_choice(&mut self, name: &'static str, value: String) -> Result<(), WorldError> {
        let choices = GRAPHICS_CHOICES
            .iter()
            .find(|(setting, _)| *setting == name)
            .map_or(&[][..], |(_, choices)| *choices);
        let value = value.trim().to_ascii_lowercase();
        if !choices.contains(&value.as_str()) {
            return Err(WorldError::Refused {
                operation: "Graphics",
                reason: format!("{name} is one of {}; got {value:?}", choices.join(", ")),
            });
        }
        self.set_setting(name, crate::session::CoreSettingValue::Text(value))
    }

    pub fn set_setting(
        &mut self,
        name: &str,
        value: crate::session::CoreSettingValue,
    ) -> Result<(), WorldError> {
        self.check()?;
        if !GRAPHICS_SETTINGS.contains(&name) {
            return Err(WorldError::Refused {
                operation: "Graphics:SetSetting",
                reason: format!(
                    "{name} is not a graphics setting (one of {})",
                    GRAPHICS_SETTINGS.join(", ")
                ),
            });
        }
        if self.world.data_model.context() == crate::datamodel::RuntimeContext::Server
            && self.world.local_player_id().is_none()
        {
            return Err(WorldError::Refused {
                operation: "Graphics:SetSetting",
                reason: "a server has no graphics settings".into(),
            });
        }
        self.world
            .request_core_setting(crate::session::CoreSettingRequest {
                name: name.to_owned(),
                value,
            });
        Ok(())
    }
}

component_view!(
    PhysicsSettingsRef,
    PhysicsSettingsMut,
    PhysicsSettingsComponent,
    "Physics",
    physics_settings,
    physics_settings_mut
);

impl PhysicsSettingsRef<'_> {
    pub fn allow_sleep(&self) -> bool {
        self.component.allow_sleep
    }
    pub fn water_viscosity(&self) -> f32 {
        self.component.water_viscosity
    }
}

fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    hasher.finish()
}

impl HttpRef<'_> {
    pub fn http_enabled(&self) -> bool {
        self.world.http_enabled
    }
}

#[asterune_macros::api(class = "Http", family = "http_service.helpers", read = HttpRef)]
impl HttpMut<'_> {
    /// Whether Astra scripts may make requests (a Rust game's own requests,
    /// `WorldEdit::http_request`, are its code's to make).
    #[api(property = "HttpEnabled", get = http_enabled)]
    pub fn set_http_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.check()?;
        self.world.http_enabled = enabled;
        Ok(())
    }

    /// A new random GUID, in curly braces unless `wrap` is false.
    #[api(
        method = "GenerateGUID",
        args = "wrap",
        returns = "string",
        parallel = "SerialOnly"
    )]
    pub fn generate_guid(&mut self, wrap: Option<bool>) -> Result<String, WorldError> {
        self.check()?;
        let mut bytes = [0u8; 16];
        bytes[..8].copy_from_slice(&random_u64().to_le_bytes());
        bytes[8..].copy_from_slice(&random_u64().to_le_bytes());
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let hex = |slice: &[u8]| -> String { slice.iter().map(|b| format!("{b:02X}")).collect() };
        let guid = format!(
            "{}-{}-{}-{}-{}",
            hex(&bytes[0..4]),
            hex(&bytes[4..6]),
            hex(&bytes[6..8]),
            hex(&bytes[8..10]),
            hex(&bytes[10..16]),
        );
        Ok(if wrap.unwrap_or(true) {
            format!("{{{guid}}}")
        } else {
            guid
        })
    }
}

#[asterune_macros::api(class = "Http", family = "http_service.queries", read = HttpRef)]
impl HttpRef<'_> {
    /// `input` with everything but letters, digits and `-_.~` percent-encoded.
    #[api(
        method = "UrlEncode",
        args = "input",
        returns = "string",
        parallel = "ReadParallel"
    )]
    pub fn url_encode(&self, input: String) -> Result<String, WorldError> {
        let mut out = String::with_capacity(input.len());
        for byte in input.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    out.push(byte as char);
                }
                _ => out.push_str(&format!("%{byte:02X}")),
            }
        }
        Ok(out)
    }
}

#[asterune_macros::api(class = "Tweens", family = "tween_service.math", read = TweensRef)]
impl TweensRef<'_> {
    /// How far along an ease of `easingStyle` and `easingDirection` is at
    /// `alpha` (0 to 1).
    #[api(
        method = "GetValue",
        args = "alpha, easingStyle, easingDirection",
        arg_types = "number, EnumItem, EnumItem",
        parallel = "ReadParallel"
    )]
    pub fn get_value(
        &self,
        alpha: f32,
        easing_style: crate::world_api::EasingStyle,
        easing_direction: crate::world_api::EasingDirection,
    ) -> Result<f32, WorldError> {
        let name = |items: &'static [(&'static str, u32)], value: u32| {
            items
                .iter()
                .find(|(_, candidate)| *candidate == value)
                .map_or("Linear", |(name, _)| name)
        };
        Ok(crate::world::tweens::tween_alpha(
            name(crate::enums::EASING_STYLES, easing_style.value()),
            name(crate::enums::EASING_DIRECTIONS, easing_direction.value()),
            alpha.clamp(0.0, 1.0),
        ))
    }

    /// One step of a critically damped spring from `current` toward
    /// `target`: where it is now, and its velocity.
    #[api(
        method = "SmoothDamp",
        args = "current, target, velocity, smoothTime, maxSpeed, deltaTime",
        returns = "(Vector3, Vector3)",
        parallel = "ReadParallel"
    )]
    pub fn smooth_damp(
        &self,
        current: glam::Vec3,
        target: glam::Vec3,
        velocity: glam::Vec3,
        smooth_time: f32,
        max_speed: Option<f32>,
        delta_time: Option<f32>,
    ) -> Result<(glam::Vec3, glam::Vec3), WorldError> {
        let smooth_time = smooth_time.max(0.0001);
        let delta = delta_time.unwrap_or(1.0 / 60.0).max(0.0);
        let omega = 2.0 / smooth_time;
        let x = omega * delta;
        let exp = 1.0 / (1.0 + x + 0.48 * x * x + 0.235 * x * x * x);
        let mut change = current - target;
        if let Some(max_speed) = max_speed {
            change = change.clamp_length_max(max_speed.max(0.0) * smooth_time);
        }
        let temp = (velocity + change * omega) * delta;
        let new_velocity = (velocity - temp * omega) * exp;
        let mut position = current - change + (change + temp) * exp;
        if (target - current).dot(position - target) > 0.0 {
            position = target;
        }
        Ok((position, new_velocity))
    }
}

#[asterune_macros::api(class = "Tags", family = "tag_service.index", read = TagsRef)]
impl TagsRef<'_> {
    /// Every instance carrying `tag`.
    #[api(
        method = "GetTagged",
        args = "tag",
        returns = "table",
        parallel = "ReadParallel"
    )]
    pub fn get_tagged(
        &self,
        tag: String,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        let scene = self.world.scene_id();
        Ok(self
            .world
            .instances()
            .tagged(&tag)
            .into_iter()
            .map(|id| crate::world_api::Handle::new(scene, id))
            .collect())
    }

    /// Every tag some instance carries.
    #[api(method = "GetAllTags", returns = "table", parallel = "ReadParallel")]
    pub fn get_all_tags(&self) -> Result<Vec<String>, WorldError> {
        Ok(self.world.instances().all_tags())
    }
}

#[asterune_macros::api(class = "Text", family = "text_service.metrics", read = TextRef)]
impl TextRef<'_> {
    /// The size `text` takes at `fontSize` points and `weight` (a
    /// `Enum.FontWeight`), wrapped at `frameSize`'s width (none when it is
    /// not above 0); `mono` measures the monospace face.
    #[api(
        method = "GetTextSize",
        args = "text, fontSize, weight, frameSize, italic, mono",
        arg_types = "string, number, EnumItem, Vector2, boolean?, boolean?",
        parallel = "ReadParallel"
    )]
    pub fn get_text_size(
        &self,
        text: String,
        font_size: f32,
        weight: crate::world_api::FontWeight,
        frame_size: glam::Vec2,
        italic: Option<bool>,
        mono: Option<bool>,
    ) -> Result<glam::Vec2, WorldError> {
        let size = font_size.clamp(1.0, 512.0);
        let max_width = if frame_size.x.is_finite() && frame_size.x > 0.0 {
            frame_size.x
        } else {
            f32::MAX
        };
        let mut face = if mono.unwrap_or(false) {
            crate::text_metrics::GuiFontFace::Mono
        } else {
            crate::text_metrics::GuiFontFace::from_weight(weight.value(), italic.unwrap_or(false))
        };
        if self.world.instances().uses_system_fonts() {
            face = face.on_system();
        }
        let bounds = crate::text_metrics::measure_text_face(&text, size, max_width, face);
        Ok(glam::Vec2::from_array(bounds))
    }

    /// The size rich `text` (its markup read, as a label with `RichText`
    /// draws it) takes at `fontSize` points and `weight`, wrapped at
    /// `frameSize`'s width (none when it is not above 0); `mono` starts it
    /// in the monospace face.
    #[api(
        method = "GetRichTextSize",
        args = "text, fontSize, weight, frameSize, mono",
        arg_types = "string, number, EnumItem, Vector2, boolean?",
        parallel = "ReadParallel"
    )]
    pub fn get_rich_text_size(
        &self,
        text: String,
        font_size: f32,
        weight: crate::world_api::FontWeight,
        frame_size: glam::Vec2,
        mono: Option<bool>,
    ) -> Result<glam::Vec2, WorldError> {
        let size = font_size.clamp(1.0, 512.0);
        let max_width = if frame_size.x.is_finite() && frame_size.x > 0.0 {
            frame_size.x
        } else {
            f32::INFINITY
        };
        let mut properties = crate::text_metrics::TextProperties::new(text);
        properties.text_size = size;
        properties.font_weight = weight.value();
        properties.font_mono = mono.unwrap_or(false);
        properties.rich_text = true;
        properties.system_font = self.world.instances().uses_system_fonts();
        properties.text_wrapped = max_width.is_finite();
        let bounds = crate::text_metrics::measure_properties(&properties, max_width);
        Ok(glam::Vec2::from_array(bounds))
    }
}

#[asterune_macros::api(class = "Tweens", family = "tween_service.tweens", read = TweensRef)]
impl TweensMut<'_> {
    /// A tween of `instance` towards `propertyTable`'s goals as `tweenInfo`
    /// says, not playing yet (`WorldEdit::play_tween` plays it from where
    /// its properties are then). Rust lets go of it with
    /// `WorldEdit::release_tween`; Astra's is let go when collected.
    #[api(
        method = "Create", args = "instance, tweenInfo, propertyTable",
        arg_types = "Instance, TweenInfo, { [string]: any }", returns = "Tween",
        parallel = "SerialOnly", reflect = method("Create")
    )]
    pub fn create(
        &mut self,
        instance: crate::world_api::Handle<crate::world_api::Instance>,
        info: crate::world::tweens::TweenInfo,
        goals: Vec<(String, crate::world::tweens::TweenValue)>,
    ) -> Result<crate::world::tweens::TweenId, crate::world_api::WorldError> {
        self.check()?;
        let target = super::handle::resolve(self.world, instance)?;
        self.world
            .plan_tween(target, info, goals)
            .map_err(|reason| WorldError::Invalid {
                property: "Tweens:Create:",
                reason,
            })
    }
}

impl super::WorldEdit<'_> {
    pub fn tweens_mut(&mut self) -> Result<TweensMut<'_>, WorldError> {
        let id = self
            .world
            .data_model
            .get_service(ClassId::Tweens)
            .ok_or(WorldError::Refused {
                operation: "Tweens",
                reason: "the place has no Tweens".into(),
            })?;
        Ok(TweensMut::unchecked(self.world, id))
    }

    pub fn play_tween(&mut self, tween: crate::world::tweens::TweenId) -> Result<(), WorldError> {
        self.world
            .play_planned_tween(tween, Vec::new())
            .map_err(|reason| WorldError::Refused {
                operation: "play the tween",
                reason,
            })
    }

    pub fn release_tween(&mut self, tween: crate::world::tweens::TweenId) {
        self.world.release_tween(tween);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HttpRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub timeout: Option<f64>,
    pub retries: u8,
    pub allowed_hosts_only: bool,
}

impl HttpRequest {
    pub fn new(method: &str, url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            method: method.to_owned(),
            ..Self::default()
        }
    }

    pub fn get(url: impl Into<String>) -> Self {
        Self::new("GET", url)
    }

    pub fn post(url: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new("POST", url).body(body)
    }

    pub fn put(url: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new("PUT", url).body(body)
    }

    pub fn patch(url: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new("PATCH", url).body(body)
    }

    pub fn delete(url: impl Into<String>) -> Self {
        Self::new("DELETE", url)
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    pub fn json(self, value: &serde_json::Value) -> Self {
        self.header("Content-Type", "application/json")
            .body(value.to_string())
    }

    pub fn timeout(mut self, seconds: f64) -> Self {
        self.timeout = Some(seconds);
        self
    }

    pub fn retries(mut self, times: u8) -> Self {
        self.retries = times;
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebSocketRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub protocols: Vec<String>,
    pub allowed_hosts_only: bool,
}

impl WebSocketRequest {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn protocol(mut self, protocol: impl Into<String>) -> Self {
        self.protocols.push(protocol.into());
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HttpCallId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HttpStreamId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WebSocketId(pub u64);

impl From<HttpCallId> for u64 {
    fn from(id: HttpCallId) -> u64 {
        id.0
    }
}

impl From<HttpStreamId> for u64 {
    fn from(id: HttpStreamId) -> u64 {
        id.0
    }
}

impl From<WebSocketId> for u64 {
    fn from(id: WebSocketId) -> u64 {
        id.0
    }
}

impl PartialEq<u64> for HttpCallId {
    fn eq(&self, other: &u64) -> bool {
        self.0 == *other
    }
}

impl PartialEq<u64> for HttpStreamId {
    fn eq(&self, other: &u64) -> bool {
        self.0 == *other
    }
}

impl PartialEq<u64> for WebSocketId {
    fn eq(&self, other: &u64) -> bool {
        self.0 == *other
    }
}

#[asterune_macros::api(class = "Http", family = "http_service.requests", read = HttpRef)]
impl HttpMut<'_> {
    /// Sends `options` and waits for the answer: Rust gets the call's ID
    /// (its answer is an `HttpResult` in `Events<HttpResult>`), Astra's call
    /// yields until it comes and returns it (`task.cancel` on the waiting
    /// thread calls it off). Refused for a URL that is not http or https.
    #[api(
        method = "Request", args = "options", arg_types = "HttpRequestOptions",
        returns = "HttpResponse", parallel = "SerialOnly", yields, reflect = method("Request")
    )]
    pub fn request(
        &mut self,
        request: crate::world_api::HttpRequest,
    ) -> Result<crate::world_api::Waits<u64>, crate::world_api::WorldError> {
        self.allowed("Http:Request")?;
        let call = request_http(self.world, request, false)?;
        Ok(crate::world_api::Waits {
            value: call,
            until: Some(crate::world_api::Wait {
                kind: crate::world_api::WaitKind::Http,
                id: call,
            }),
        })
    }

    /// Sends `options` and gives its body back as it arrives: Rust reads
    /// `Events<HttpStreamEvent>` (opened with the status and headers, each
    /// piece received, each server-sent event of a `text/event-stream`,
    /// finished), Astra gets an `HttpStream` with those as signals.
    #[api(
        method = "Stream", args = "options", arg_types = "HttpRequestOptions",
        returns = "HttpStream", parallel = "SerialOnly", reflect = method("Stream")
    )]
    pub fn stream(
        &mut self,
        request: crate::world_api::HttpRequest,
    ) -> Result<HttpStreamId, crate::world_api::WorldError> {
        self.allowed("Http:Stream")?;
        request_http(self.world, request, true).map(HttpStreamId)
    }

    /// Opens a WebSocket: Rust reads `Events<WebSocketEvent>` (opened, each
    /// message, closed) and writes with `send`, Astra gets a `WebSocket`
    /// with those as signals and `Send`/`Close`. At most 64 open at once.
    #[api(
        method = "WebSocket", args = "options", arg_types = "WebSocketOptions",
        returns = "WebSocket", parallel = "SerialOnly", reflect = method("WebSocket")
    )]
    pub fn web_socket(
        &mut self,
        request: crate::world_api::WebSocketRequest,
    ) -> Result<WebSocketId, crate::world_api::WorldError> {
        self.allowed("Http:WebSocket")?;
        connect_web_socket(self.world, request).map(WebSocketId)
    }
}

impl HttpMut<'_> {
    fn allowed(&mut self, operation: &'static str) -> Result<(), WorldError> {
        self.check()?;
        let refused = |reason: &str| WorldError::Refused {
            operation,
            reason: reason.into(),
        };
        if !self.world.http_enabled {
            return Err(refused("Http requests are not enabled"));
        }
        Ok(())
    }

    pub fn cancel(&mut self, call: impl Into<u64>) -> bool {
        self.world.cancel_http(call.into())
    }

    pub fn send(&mut self, socket: WebSocketId, text: impl Into<String>) -> Result<(), WorldError> {
        self.world
            .send_web_socket(socket.0, crate::session::SocketMessage::Text(text.into()))
            .map_err(|reason| WorldError::Refused {
                operation: "WebSocket:Send",
                reason,
            })
    }

    pub fn send_binary(&mut self, socket: WebSocketId, bytes: Vec<u8>) -> Result<(), WorldError> {
        self.world
            .send_web_socket(socket.0, crate::session::SocketMessage::Binary(bytes))
            .map_err(|reason| WorldError::Refused {
                operation: "WebSocket:Send",
                reason,
            })
    }

    pub fn close(&mut self, socket: WebSocketId, code: u16, reason: &str) {
        self.world.close_web_socket(socket.0, code, reason);
    }
}

impl HttpRef<'_> {
    pub fn call(&self, call: impl Into<u64>) -> Option<crate::world::HttpCall> {
        self.world.http_call(call.into()).cloned()
    }
}

pub fn request_http(
    world: &mut World,
    request: HttpRequest,
    stream: bool,
) -> Result<u64, WorldError> {
    let operation = if stream {
        "Http:Stream"
    } else {
        "Http:Request"
    };
    let refused = |reason: String| WorldError::Refused { operation, reason };
    if !(request.url.starts_with("http://") || request.url.starts_with("https://")) {
        return Err(refused(format!(
            "Http requests can only be sent to http or https URLs, got '{}'",
            request.url
        )));
    }
    if let Some(timeout) = request.timeout
        && !(timeout.is_finite() && timeout > 0.0)
    {
        return Err(refused(format!(
            "Timeout must be a positive number of seconds, got {timeout}"
        )));
    }
    if request.retries > 10 {
        return Err(refused(format!(
            "Retries is at most 10, got {}",
            request.retries
        )));
    }
    if !world.admit_http_request() {
        return Err(refused("Number of requests exceeded limit".into()));
    }
    let method = if request.method.is_empty() {
        "GET".to_owned()
    } else {
        request.method.to_uppercase()
    };
    let mut headers = request.headers;
    if request.body.is_some()
        && !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
    {
        headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
    }
    Ok(world.request_http(crate::session::HttpRequestMessage {
        call_id: 0,
        method,
        url: request.url,
        body: request.body,
        headers,
        timeout: request.timeout,
        retries: request.retries,
        stream,
        allowed_hosts_only: request.allowed_hosts_only,
    }))
}

pub(crate) fn connect_web_socket(
    world: &mut World,
    request: WebSocketRequest,
) -> Result<u64, WorldError> {
    let refused = |reason: String| WorldError::Refused {
        operation: "Http:WebSocket",
        reason,
    };
    if !(request.url.starts_with("ws://") || request.url.starts_with("wss://")) {
        return Err(refused(format!(
            "a WebSocket opens a ws or wss URL, got '{}'",
            request.url
        )));
    }
    if !world.admit_http_request() {
        return Err(refused("Number of requests exceeded limit".into()));
    }
    world
        .connect_web_socket(crate::session::WebSocketOpenMessage {
            call_id: 0,
            url: request.url,
            headers: request.headers,
            protocols: request.protocols,
            allowed_hosts_only: request.allowed_hosts_only,
        })
        .map_err(refused)
}

impl<'w> super::WorldRead<'w> {
    pub fn graphics(&self) -> Option<GraphicsRef<'w>> {
        let id = self.world.data_model.get_service(ClassId::Graphics)?;
        GraphicsRef::of(self.world, id).ok()
    }

    pub fn http(&self) -> Option<HttpRef<'w>> {
        let id = self.world.data_model.get_service(ClassId::Http)?;
        HttpRef::of(self.world, id).ok()
    }
}

impl super::WorldEdit<'_> {
    pub fn graphics(&mut self) -> Option<GraphicsMut<'_>> {
        let id = self.world.data_model.get_service(ClassId::Graphics)?;
        Some(GraphicsMut::unchecked(self.world, id))
    }

    pub fn http(&mut self) -> Result<HttpMut<'_>, WorldError> {
        let id = self
            .world
            .data_model
            .get_service(ClassId::Http)
            .ok_or(WorldError::Refused {
                operation: "Http",
                reason: "the place has no Http".into(),
            })?;
        Ok(HttpMut::unchecked(self.world, id))
    }
}
