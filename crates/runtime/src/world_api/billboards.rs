use super::math::Vec3;
use super::{BillboardGui, Handle, WorldEdit, WorldError, WorldRead};
use crate::gui::GuiLayerComponent;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::World;

#[derive(Clone, Copy)]
pub struct BillboardRef<'w> {
    component: &'w GuiLayerComponent,
    scene: super::SceneId,
}

impl<'w> BillboardRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) => match (&node.component, node.class) {
                (InstanceComponent::GuiLayer(component), ClassId::BillboardGui) => Ok(Self {
                    component,
                    scene: world.scene_id(),
                }),
                (_, class) => Err(WorldError::WrongClass {
                    expected: "BillboardGui",
                    found: class.name(),
                    id,
                }),
            },
            None => Err(WorldError::Gone {
                class: "BillboardGui",
                id,
            }),
        }
    }
}

pub struct BillboardMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> BillboardMut<'w> {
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
        BillboardRef::of(self.world, self.id)?;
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

impl BillboardRef<'_> {
    pub fn view_offset(&self) -> Vec3 {
        Vec3::from_array(self.component.view_offset)
    }

    pub fn extents_offset(&self) -> Vec3 {
        Vec3::from_array(self.component.extents_offset)
    }

    pub fn always_on_top(&self) -> bool {
        self.component.always_on_top
    }
}

#[asterune_macros::api(class = "BillboardGui", family = "billboard_gui.placement", read = BillboardRef)]
impl BillboardMut<'_> {
    /// Its offset from its adornee, in the camera's frame (metres).
    #[api(
        property = "ViewOffset", get = view_offset, replicate, changed,
        reflect = property("ViewOffset", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_view_offset(&mut self, offset: Vec3) -> Result<(), WorldError> {
        self.set("ViewOffset", offset.to_array(), |layer| {
            &mut layer.view_offset
        })
    }

    /// Its offset from its adornee, in the adornee's extents.
    #[api(
        property = "ExtentsOffset", get = extents_offset, replicate, changed,
        reflect = property("ExtentsOffset", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_extents_offset(&mut self, offset: Vec3) -> Result<(), WorldError> {
        self.set("ExtentsOffset", offset.to_array(), |layer| {
            &mut layer.extents_offset
        })
    }

    /// Whether it draws over the world rather than in it.
    #[api(
        property = "AlwaysOnTop", get = always_on_top, replicate, changed,
        reflect = property("AlwaysOnTop", Variant::Bool(false))
    )]
    pub fn set_always_on_top(&mut self, on_top: bool) -> Result<(), WorldError> {
        self.set("AlwaysOnTop", on_top, |layer| &mut layer.always_on_top)
    }
}

impl BillboardRef<'_> {
    pub fn enabled(&self) -> bool {
        self.component.enabled
    }
    pub fn adornee(&self) -> Option<Handle<super::Instance>> {
        self.component.adornee.map(|id| Handle::new(self.scene, id))
    }
    pub fn size(&self) -> super::UDim2 {
        super::UDim2::from_values(self.component.size)
    }
    pub fn size_offset(&self) -> glam::Vec2 {
        glam::Vec2::from_array(self.component.size_offset)
    }
    pub fn active(&self) -> bool {
        self.component.active
    }
    pub fn player_to_hide_from(&self) -> Option<Handle<super::Instance>> {
        self.component
            .player_to_hide_from
            .map(|id| Handle::new(self.scene, id))
    }
}

#[asterune_macros::api(class = "BillboardGui", family = "billboard_gui.layer", read = BillboardRef)]
impl BillboardMut<'_> {
    /// Whether it shows.
    #[api(property = "Enabled", get = enabled, replicate, changed)]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set("Enabled", enabled, |layer| &mut layer.enabled)
    }

    /// What it hangs off (its parent, when none).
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

    /// Its size: a share of the view plus pixels.
    #[api(
        property = "Size", get = size, replicate, changed,
        reflect = {
            let zero = UDimValue { scale: 0.0, offset: 0 };
            property("Size", Variant::UDim2([zero, zero]))
        }
    )]
    pub fn set_size(&mut self, size: crate::world_api::UDim2) -> Result<(), WorldError> {
        self.set("Size", size.to_values(), |layer| &mut layer.size)
    }

    /// Its offset, in its own size.
    #[api(
        property = "SizeOffset", get = size_offset, replicate, changed,
        reflect = property("SizeOffset", Variant::Vector2([0.0; 2]))
    )]
    pub fn set_size_offset(&mut self, offset: glam::Vec2) -> Result<(), WorldError> {
        if !offset.is_finite() {
            return Err(WorldError::Invalid {
                property: "SizeOffset",
                reason: "must be finite".into(),
            });
        }
        self.set("SizeOffset", offset.to_array(), |layer| {
            &mut layer.size_offset
        })
    }

    /// Whether it takes the pointer, so clicks do not reach the world.
    #[api(
        property = "Active", get = active, replicate, changed,
        reflect = property("Active", Variant::Bool(false))
    )]
    pub fn set_active(&mut self, active: bool) -> Result<(), WorldError> {
        self.set("Active", active, |layer| &mut layer.active)
    }

    /// The player it is hidden from: a Player or nil.
    #[api(
        property = "PlayerToHideFrom", get = player_to_hide_from, ty = "Player?", replicate, changed,
        reflect = property("PlayerToHideFrom", Variant::Instance(None))
    )]
    pub fn set_player_to_hide_from(
        &mut self,
        player: Option<crate::world_api::Handle<crate::world_api::Instance>>,
    ) -> Result<(), WorldError> {
        let player = match player {
            Some(player) => {
                let id = super::handle::resolve(self.world, player)?;
                if self.world.node(id).map(|node| node.class) != Some(ClassId::Player) {
                    return Err(WorldError::Invalid {
                        property: "PlayerToHideFrom",
                        reason: "takes a Player or nil".into(),
                    });
                }
                Some(id)
            }
            None => None,
        };
        self.set("PlayerToHideFrom", player, |layer| {
            &mut layer.player_to_hide_from
        })
    }
}

impl WorldRead<'_> {
    pub fn billboard(
        &self,
        billboard: Handle<BillboardGui>,
    ) -> Result<BillboardRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, billboard)?;
        BillboardRef::of(self.world, id)
    }
}

impl WorldEdit<'_> {
    pub fn billboard_mut(
        &mut self,
        billboard: Handle<BillboardGui>,
    ) -> Result<BillboardMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, billboard)?;
        BillboardRef::of(self.world, id)?;
        Ok(BillboardMut::unchecked(self.world, id))
    }
}
