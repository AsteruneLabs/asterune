use super::finite;
use super::particles::NormalId;
use super::{EngineEnum, WorldError};
use crate::gui::GuiLayerComponent;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::World;

super::engine_enum::engine_enum! {
    SurfaceGuiSizingMode = "SurfaceGuiSizingMode", crate::enums::SURFACE_GUI_SIZING_MODES {
        FixedSize = 0,
        PixelsPerMeter = 1,
    }
}

#[derive(Clone, Copy)]
pub struct SurfaceGuiRef<'w> {
    layer: &'w GuiLayerComponent,
    scene: super::SceneId,
}

impl<'w> SurfaceGuiRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) => match (&node.component, node.class) {
                (InstanceComponent::GuiLayer(layer), ClassId::SurfaceGui) => Ok(Self {
                    layer,
                    scene: world.scene_id(),
                }),
                (_, class) => Err(WorldError::WrongClass {
                    expected: "SurfaceGui",
                    found: class.name(),
                    id,
                }),
            },
            None => Err(WorldError::Gone {
                class: "SurfaceGui",
                id,
            }),
        }
    }

    pub fn enabled(&self) -> bool {
        self.layer.enabled
    }
    pub fn adornee(&self) -> Option<super::Handle<super::Instance>> {
        self.layer
            .adornee
            .map(|id| super::Handle::new(self.scene, id))
    }
    pub fn active(&self) -> bool {
        self.layer.active
    }
    pub fn face(&self) -> NormalId {
        NormalId::from_value(u32::from(self.layer.face)).unwrap_or(NormalId::Front)
    }
    pub fn always_on_top(&self) -> bool {
        self.layer.always_on_top
    }
    pub fn light_influence(&self) -> f32 {
        self.layer.light_influence
    }
    pub fn brightness(&self) -> f32 {
        self.layer.brightness
    }
    pub fn sizing_mode(&self) -> SurfaceGuiSizingMode {
        SurfaceGuiSizingMode::from_value(u32::from(self.layer.sizing_mode))
            .unwrap_or(SurfaceGuiSizingMode::FixedSize)
    }
    pub fn pixels_per_meter(&self) -> f32 {
        self.layer.pixels_per_metre
    }
    pub fn canvas_size(&self) -> glam::Vec2 {
        glam::Vec2::from_array(self.layer.canvas_size)
    }
}

pub struct SurfaceGuiMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> SurfaceGuiMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    fn set<T: PartialEq>(
        &mut self,
        name: &'static str,
        value: T,
        field: impl FnOnce(&mut GuiLayerComponent) -> &mut T,
    ) -> Result<(), WorldError> {
        SurfaceGuiRef::of(self.world, self.id)?;
        let id = self.id;
        let changed = self
            .world
            .instances_mut()
            .edit_gui_layer(id, |layer| {
                let slot = field(layer);
                let changed = *slot != value;
                *slot = value;
                changed
            })
            .unwrap_or(false);
        if changed {
            self.world.instances_mut().notify_changed(id, name);
        }
        Ok(())
    }
}

#[asterune_macros::api(class = "SurfaceGui", family = "surface_gui.surface", read = SurfaceGuiRef)]
impl SurfaceGuiMut<'_> {
    /// Whether it shows.
    #[api(property = "Enabled", get = enabled, replicate, changed)]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set("Enabled", enabled, |layer| &mut layer.enabled)
    }

    /// The part it is drawn on (its parent's, when none).
    #[api(
        property = "Adornee", get = adornee, replicate, changed,
        reflect = property("Adornee", Variant::Instance(None))
    )]
    pub fn set_adornee(
        &mut self,
        adornee: Option<crate::world_api::Handle<crate::world_api::Instance>>,
    ) -> Result<(), WorldError> {
        let adornee = adornee.map(|handle| handle.id());
        self.set("Adornee", adornee, |layer| &mut layer.adornee)
    }

    /// Whether it takes the pointer, so clicks do not reach the world.
    #[api(
        property = "Active", get = active, replicate, changed,
        reflect = property("Active", Variant::Bool(true))
    )]
    pub fn set_active(&mut self, active: bool) -> Result<(), WorldError> {
        self.set("Active", active, |layer| &mut layer.active)
    }

    /// Which face of the part it is drawn on.
    #[api(
        property = "Face", get = face, ty = "Enum.NormalId", replicate, changed,
        reflect = property("Face", Variant::Enum(EnumValue { enum_name: "NormalId", value: 5 }))
    )]
    pub fn set_face(&mut self, face: crate::world_api::NormalId) -> Result<(), WorldError> {
        self.set("Face", face.value() as u8, |layer| &mut layer.face)
    }

    /// Whether it draws over everything rather than in the world (lit or
    /// glowing, under the world's post-processing).
    #[api(
        property = "AlwaysOnTop", get = always_on_top, replicate, changed,
        reflect = property("AlwaysOnTop", Variant::Bool(false))
    )]
    pub fn set_always_on_top(&mut self, on_top: bool) -> Result<(), WorldError> {
        self.set("AlwaysOnTop", on_top, |layer| &mut layer.always_on_top)
    }

    /// How much the world's light shades it, 0 to 1.
    #[api(
        property = "LightInfluence", get = light_influence, replicate, changed,
        reflect = property("LightInfluence", Variant::Float(0.0))
    )]
    pub fn set_light_influence(&mut self, influence: f32) -> Result<(), WorldError> {
        let influence = finite("LightInfluence", influence)?.clamp(0.0, 1.0);
        self.set("LightInfluence", influence, |layer| {
            &mut layer.light_influence
        })
    }

    /// A multiplier on the light it gives off (at least 0; above 1 it
    /// glows).
    #[api(
        property = "Brightness", get = brightness, replicate, changed,
        reflect = property("Brightness", Variant::Float(1.0))
    )]
    pub fn set_brightness(&mut self, brightness: f32) -> Result<(), WorldError> {
        let brightness = finite("Brightness", brightness)?.max(0.0);
        self.set("Brightness", brightness, |layer| &mut layer.brightness)
    }

    /// How big its canvas is.
    #[api(
        property = "SizingMode", get = sizing_mode, ty = "Enum.SurfaceGuiSizingMode", replicate, changed,
        reflect = property("SizingMode", Variant::Enum(EnumValue { enum_name: "SurfaceGuiSizingMode", value: 0 }))
    )]
    pub fn set_sizing_mode(
        &mut self,
        mode: crate::world_api::SurfaceGuiSizingMode,
    ) -> Result<(), WorldError> {
        self.set("SizingMode", mode.value() as u8, |layer| {
            &mut layer.sizing_mode
        })
    }

    /// Canvas pixels per metre of its face, when sized so (0 or more; kept
    /// above a thousandth).
    #[api(
        property = "PixelsPerMeter", get = pixels_per_meter, replicate, changed,
        reflect = property("PixelsPerMeter", Variant::Float(f64::from(crate::gui::DEFAULT_PIXELS_PER_METRE)))
    )]
    pub fn set_pixels_per_meter(&mut self, pixels: f32) -> Result<(), WorldError> {
        let pixels = finite("PixelsPerMeter", pixels)?;
        if pixels < 0.0 {
            return Err(WorldError::Invalid {
                property: "PixelsPerMeter",
                reason: "must be 0 or more".into(),
            });
        }
        self.set("PixelsPerMeter", pixels.max(1.0e-3), |layer| {
            &mut layer.pixels_per_metre
        })
    }

    /// Its canvas's size in pixels, when fixed (below 0 is 0).
    #[api(
        property = "CanvasSize", get = canvas_size, replicate, changed,
        reflect = property("CanvasSize", Variant::Vector2([800.0, 600.0]))
    )]
    pub fn set_canvas_size(&mut self, size: glam::Vec2) -> Result<(), WorldError> {
        if !size.is_finite() {
            return Err(WorldError::Invalid {
                property: "CanvasSize",
                reason: "must be finite".into(),
            });
        }
        let size = size.max(glam::Vec2::ZERO).to_array();
        self.set("CanvasSize", size, |layer| &mut layer.canvas_size)
    }
}
