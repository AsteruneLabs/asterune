use glam::Vec3;

use super::finite;
use super::math::{Color, Transform};
use super::{EngineEnum, Handle, WorldError};
use crate::gui::SceneProperties;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::World;

super::engine_enum::engine_enum! {
    SceneFraming = "SceneFraming", crate::enums::SCENE_FRAMINGS {
        Manual = 0,
        Fit = 1,
        Orbit = 2,
    }
}

super::engine_enum::engine_enum! {
    SceneRenderMode = "SceneRenderMode", crate::enums::SCENE_RENDER_MODES {
        OnChange = 0,
        Always = 1,
        Manual = 2,
    }
}

#[derive(Clone, Copy)]
pub struct SceneFrameRef<'w> {
    scene: &'w SceneProperties,
    world: &'w World,
    id: InstanceId,
}

impl<'w> SceneFrameRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        let node = world.node(id).ok_or(WorldError::Gone {
            class: "SceneFrame",
            id,
        })?;
        match (&node.component, node.class) {
            (InstanceComponent::GuiObject(gui), ClassId::SceneFrame) => gui
                .scene
                .as_deref()
                .map(|scene| Self { scene, world, id })
                .ok_or(WorldError::Gone {
                    class: "SceneFrame",
                    id,
                }),
            (_, class) => Err(WorldError::WrongClass {
                expected: "SceneFrame",
                found: class.name(),
                id,
            }),
        }
    }

    pub fn camera_transform(&self) -> Transform {
        Transform::new(self.scene.camera_position, self.scene.camera_rotation)
    }
    pub fn field_of_view(&self) -> f32 {
        self.scene.field_of_view
    }
    pub fn current_camera(&self) -> Option<Handle<super::Camera>> {
        self.scene
            .current_camera
            .map(|id| Handle::new(self.world.scene_id(), id))
    }
    pub fn framing(&self) -> SceneFraming {
        SceneFraming::from_value(u32::from(self.scene.framing)).unwrap_or(SceneFraming::Manual)
    }
    pub fn framing_padding(&self) -> f32 {
        self.scene.framing_padding
    }
    pub fn orbit_speed(&self) -> f32 {
        self.scene.orbit_speed
    }
    pub fn ambient(&self) -> Color {
        Color::from_array(self.scene.ambient)
    }
    pub fn light_color(&self) -> Color {
        Color::from_array(self.scene.light_color)
    }
    pub fn light_direction(&self) -> Vec3 {
        self.scene.light_direction
    }
    pub fn light_brightness(&self) -> f32 {
        self.scene.brightness
    }
    pub fn environment(&self) -> bool {
        self.scene.environment
    }
    pub fn tint(&self) -> Color {
        Color::from_array(self.scene.tint)
    }
    pub fn tint_transparency(&self) -> f32 {
        self.scene.tint_transparency
    }
    pub fn resolution(&self) -> f32 {
        self.scene.resolution
    }
    pub fn render_mode(&self) -> SceneRenderMode {
        SceneRenderMode::from_value(u32::from(self.scene.render_mode))
            .unwrap_or(SceneRenderMode::OnChange)
    }
    pub fn shows_world(&self) -> bool {
        self.scene.shows_world
    }
}

pub struct SceneFrameMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> SceneFrameMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    fn edit(
        &mut self,
        member: Option<&'static str>,
        change: impl FnOnce(&mut SceneProperties),
    ) -> Result<(), WorldError> {
        SceneFrameRef::of(self.world, self.id)?;
        let id = self.id;
        let changed = self.world.instances_mut().edit_gui(id, |gui| {
            let scene = gui.scene.as_deref_mut()?;
            let before = *scene;
            change(scene);
            Some(*scene != before)
        });
        if let Some(member) = member
            && changed.flatten() == Some(true)
        {
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }
}

fn channels(color: Color) -> [f32; 3] {
    color.to_array().map(|channel| channel.clamp(0.0, 1.0))
}

#[asterune_macros::api(class = "SceneFrame", family = "scene_frame.view", read = SceneFrameRef)]
impl SceneFrameMut<'_> {
    /// Where its camera is, when its framing is Manual.
    #[api(
        property = "CameraTransform", get = camera_transform, replicate, changed,
        reflect = {
            let scene = crate::gui::SceneProperties::default();
            property("CameraTransform", Variant::Transform(TransformValue {
                position: scene.camera_position.to_array(),
                rotation: scene.camera_rotation.to_array(),
            }))
        }
    )]
    pub fn set_camera_transform(
        &mut self,
        frame: crate::world_api::Transform,
    ) -> Result<(), WorldError> {
        if !frame.position.is_finite() || !frame.rotation.is_finite() {
            return Err(WorldError::Invalid {
                property: "CameraTransform",
                reason: "must be finite".into(),
            });
        }
        self.edit(Some("CameraTransform"), |scene| {
            scene.camera_position = frame.position;
            scene.camera_rotation = frame.rotation.normalize();
        })
    }

    /// How wide its camera sees, in degrees (1 to 120).
    #[api(
        property = "FieldOfView", get = field_of_view, replicate, changed,
        reflect = property("FieldOfView", Variant::Float(f64::from(crate::gui::SceneProperties::default().field_of_view)))
    )]
    pub fn set_field_of_view(&mut self, degrees: f32) -> Result<(), WorldError> {
        let degrees = finite("FieldOfView", degrees)?.clamp(1.0, 120.0);
        self.edit(Some("FieldOfView"), |scene| scene.field_of_view = degrees)
    }

    /// The Camera it takes its view from: a Camera or nil.
    #[api(
        property = "CurrentCamera", get = current_camera, replicate, changed,
        reflect = property("CurrentCamera", Variant::Instance(None))
    )]
    pub fn set_current_camera(
        &mut self,
        camera: Option<crate::world_api::Handle<crate::world_api::Camera>>,
    ) -> Result<(), WorldError> {
        let camera = camera
            .map(|camera| super::handle::resolve(self.world, camera))
            .transpose()?;
        if let Some(id) = camera
            && self.world.node(id).map(|node| node.class) != Some(ClassId::Camera)
        {
            return Err(WorldError::Invalid {
                property: "CurrentCamera",
                reason: "expects a Camera or nil".into(),
            });
        }
        self.edit(Some("CurrentCamera"), |scene| scene.current_camera = camera)
    }

    /// How its camera is placed.
    #[api(
        property = "Framing", get = framing, ty = "Enum.SceneFraming", replicate, changed,
        reflect = property("Framing", Variant::Enum(EnumValue {
            enum_name: "SceneFraming",
            value: u32::from(crate::gui::SceneProperties::default().framing),
        }))
    )]
    pub fn set_framing(
        &mut self,
        framing: crate::world_api::SceneFraming,
    ) -> Result<(), WorldError> {
        self.edit(Some("Framing"), |scene| {
            scene.framing = framing.value() as u8
        })
    }

    /// How much room a fitted view leaves around its contents (at least 1).
    #[api(
        property = "FramingPadding", get = framing_padding, replicate, changed,
        reflect = property("FramingPadding", Variant::Float(f64::from(crate::gui::SceneProperties::default().framing_padding)))
    )]
    pub fn set_framing_padding(&mut self, padding: f32) -> Result<(), WorldError> {
        let padding = finite("FramingPadding", padding)?.max(1.0);
        self.edit(Some("FramingPadding"), |scene| {
            scene.framing_padding = padding
        })
    }

    /// How fast an orbiting camera circles, in radians a second.
    #[api(
        property = "OrbitSpeed", get = orbit_speed, replicate, changed,
        reflect = property("OrbitSpeed", Variant::Float(f64::from(crate::gui::SceneProperties::default().orbit_speed)))
    )]
    pub fn set_orbit_speed(&mut self, speed: f32) -> Result<(), WorldError> {
        let speed = finite("OrbitSpeed", speed)?;
        self.edit(Some("OrbitSpeed"), |scene| scene.orbit_speed = speed)
    }

    /// The light everywhere in it.
    #[api(
        property = "Ambient", get = ambient, replicate, changed,
        reflect = appearance("Ambient", Variant::Color(crate::gui::SceneProperties::default().ambient))
    )]
    pub fn set_ambient(&mut self, ambient: crate::world_api::Color) -> Result<(), WorldError> {
        self.edit(Some("Ambient"), |scene| scene.ambient = channels(ambient))
    }

    /// The colour of its light.
    #[api(
        property = "LightColor", get = light_color, replicate, changed,
        reflect = appearance("LightColor", Variant::Color(crate::gui::SceneProperties::default().light_color))
    )]
    pub fn set_light_color(&mut self, color: crate::world_api::Color) -> Result<(), WorldError> {
        self.edit(Some("LightColor"), |scene| {
            scene.light_color = channels(color)
        })
    }

    /// The way its light shines (made unit length unless it nearly is; a
    /// zero one shines the default way).
    #[api(
        property = "LightDirection", get = light_direction, replicate, changed,
        reflect = property("LightDirection", Variant::Vector3(crate::gui::SceneProperties::default().light_direction.to_array()))
    )]
    pub fn set_light_direction(&mut self, direction: glam::Vec3) -> Result<(), WorldError> {
        let direction = if direction.is_finite() && (direction.length() - 1.0).abs() <= 1.0e-2 {
            direction
        } else {
            direction.normalize_or(Vec3::new(0.45, -0.72, -0.53))
        };
        self.edit(Some("LightDirection"), |scene| {
            scene.light_direction = direction;
        })
    }

    /// How bright its light is (at least 0).
    #[api(
        property = "LightBrightness", get = light_brightness, replicate, changed,
        reflect = appearance("LightBrightness", Variant::Float(f64::from(crate::gui::SceneProperties::default().brightness)))
    )]
    pub fn set_light_brightness(&mut self, brightness: f32) -> Result<(), WorldError> {
        let brightness = finite("LightBrightness", brightness)?.max(0.0);
        self.edit(Some("LightBrightness"), |scene| {
            scene.brightness = brightness
        })
    }

    /// Whether the world's sky lights and reflects in it.
    #[api(
        property = "Environment", get = environment, replicate, changed,
        reflect = appearance("Environment", Variant::Bool(crate::gui::SceneProperties::default().environment))
    )]
    pub fn set_environment(&mut self, environment: bool) -> Result<(), WorldError> {
        self.edit(Some("Environment"), |scene| scene.environment = environment)
    }

    /// The colour it is tinted.
    #[api(
        property = "Tint", get = tint, replicate, changed,
        reflect = appearance("Tint", Variant::Color(crate::gui::SceneProperties::default().tint))
    )]
    pub fn set_tint(&mut self, tint: crate::world_api::Color) -> Result<(), WorldError> {
        self.edit(Some("Tint"), |scene| scene.tint = channels(tint))
    }

    /// How see-through its tint is (0 to 1).
    #[api(
        property = "TintTransparency", get = tint_transparency, replicate, changed,
        reflect = appearance("TintTransparency", Variant::Float(f64::from(crate::gui::SceneProperties::default().tint_transparency)))
    )]
    pub fn set_tint_transparency(&mut self, transparency: f32) -> Result<(), WorldError> {
        let transparency = finite("TintTransparency", transparency)?.clamp(0.0, 1.0);
        self.edit(Some("TintTransparency"), |scene| {
            scene.tint_transparency = transparency;
        })
    }

    /// How many pixels it draws per screen pixel (0.25 to 4).
    #[api(
        property = "Resolution", get = resolution, replicate, changed,
        reflect = property("Resolution", Variant::Float(f64::from(crate::gui::SceneProperties::default().resolution)))
    )]
    pub fn set_resolution(&mut self, resolution: f32) -> Result<(), WorldError> {
        let resolution = finite("Resolution", resolution)?.clamp(0.25, 4.0);
        self.edit(Some("Resolution"), |scene| scene.resolution = resolution)
    }

    /// When it draws.
    #[api(
        property = "RenderMode", get = render_mode, ty = "Enum.SceneRenderMode", replicate, changed,
        reflect = property("RenderMode", Variant::Enum(EnumValue {
            enum_name: "SceneRenderMode",
            value: u32::from(crate::gui::SceneProperties::default().render_mode),
        }))
    )]
    pub fn set_render_mode(
        &mut self,
        mode: crate::world_api::SceneRenderMode,
    ) -> Result<(), WorldError> {
        self.edit(Some("RenderMode"), |scene| {
            scene.render_mode = mode.value() as u8
        })
    }

    /// Whether it shows the live world from its CurrentCamera rather than
    /// its own contents.
    #[api(
        property = "ShowsWorld", get = shows_world, replicate, changed,
        reflect = property("ShowsWorld", Variant::Bool(crate::gui::SceneProperties::default().shows_world))
    )]
    pub fn set_shows_world(&mut self, shows: bool) -> Result<(), WorldError> {
        self.edit(Some("ShowsWorld"), |scene| scene.shows_world = shows)
    }

    /// Asks it to draw again (when its RenderMode is Manual).
    #[api(method = "Redraw", returns = "", parallel = "SerialOnly", reflect = method("Redraw"))]
    pub fn redraw(&mut self) -> Result<(), WorldError> {
        self.edit(None, |scene| {
            scene.redraw_request = scene.redraw_request.wrapping_add(1);
        })
    }
}

#[asterune_macros::api(class = "SceneFrame", family = "scene_frame.drawing", read = SceneFrameRef)]
impl SceneFrameRef<'_> {
    /// The middle and size of the box around its contents (zero when it
    /// holds nothing).
    #[api(
        method = "GetContentBounds", returns = "(Vector3, Vector3)", parallel = "ReadParallel",
        reflect = method("GetContentBounds")
    )]
    pub fn get_content_bounds(&self) -> Result<(glam::Vec3, glam::Vec3), WorldError> {
        Ok(
            crate::gui::scene_content_bounds(self.world.instances(), self.id)
                .unwrap_or((Vec3::ZERO, Vec3::ZERO)),
        )
    }
}
