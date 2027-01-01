use super::{Handle, Object, SceneId, WorldError};
use crate::instance::{ClassId, InstanceComponent, InstanceId, PathfindingComponent};
use crate::world::World;

macro_rules! pathfinding_view {
    ($read:ident, $write:ident, $class:ident) => {
        #[doc = concat!("Read-only access to `", stringify!($class), "`.")]
        #[derive(Clone, Copy)]
        pub struct $read<'w> {
            settings: &'w PathfindingComponent,
            #[allow(dead_code)]
            scene: SceneId,
        }

        impl<'w> $read<'w> {
            #[doc = concat!("Returns a view if `id` identifies a `", stringify!($class), "`.")]
            #[doc(hidden)]
            pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
                match world.node(id) {
                    Some(node) if node.class == ClassId::$class => match &node.component {
                        InstanceComponent::Pathfinding(settings) => Ok(Self {
                            settings,
                            scene: world.scene_id(),
                        }),
                        _ => Err(super::component_view::wrong(world, id, stringify!($class))),
                    },
                    _ => Err(super::component_view::wrong(world, id, stringify!($class))),
                }
            }

            pub fn label(&self) -> String {
                self.settings.label.clone()
            }
        }

        #[doc = concat!("Mutable access to `", stringify!($class), "`. Setters record changes in the journal.")]
        pub struct $write<'w> {
            world: &'w mut World,
            id: InstanceId,
        }

        impl<'w> $write<'w> {
            #[doc = concat!("Each operation verifies that `id` still identifies a `", stringify!($class), "`.")]
            #[doc(hidden)]
            pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
                Self { world, id }
            }

            fn set<T: PartialEq>(
                &mut self,
                name: &'static str,
                value: T,
                field: impl FnOnce(&mut PathfindingComponent) -> &mut T,
            ) -> Result<(), WorldError> {
                $read::of(self.world, self.id)?;
                let id = self.id;
                let Some(InstanceComponent::Pathfinding(settings)) =
                    self.world.node_mut(id).map(|node| &mut node.component)
                else {
                    return Err(super::component_view::wrong(self.world, id, stringify!($class)));
                };
                let slot = field(settings);
                if *slot != value {
                    *slot = value;
                    self.world.instances_mut().notify_changed(id, name);
                }
                Ok(())
            }
        }
    };
}

pathfinding_view!(PathfindingLinkRef, PathfindingLinkMut, PathfindingLink);

impl PathfindingLinkRef<'_> {
    pub fn attachment0(&self) -> Option<Handle<Object>> {
        self.settings
            .attachment0
            .map(|id| Handle::new(self.scene, id))
    }
    pub fn attachment1(&self) -> Option<Handle<Object>> {
        self.settings
            .attachment1
            .map(|id| Handle::new(self.scene, id))
    }
    pub fn is_bidirectional(&self) -> bool {
        self.settings.bidirectional
    }
}

#[asterune_macros::api(
    class = "PathfindingLink", family = "pathfinding_link.ends", read = PathfindingLinkRef
)]
impl PathfindingLinkMut<'_> {
    /// The name an agent's `Costs` prices crossing it by.
    #[api(
        property = "Label", get = label, replicate, changed,
        reflect = property("Label", Variant::String(String::new()))
    )]
    pub fn set_label(&mut self, label: String) -> Result<(), WorldError> {
        self.set("Label", label, |settings| &mut settings.label)
    }

    /// The attachment the link starts at (an Attachment, or none).
    #[api(
        property = "Attachment0", get = attachment0, replicate, changed,
        reflect = property("Attachment0", Variant::Instance(None))
    )]
    pub fn set_attachment0(
        &mut self,
        attachment: Option<Handle<Object>>,
    ) -> Result<(), WorldError> {
        self.set("Attachment0", attachment.map(Handle::id), |settings| {
            &mut settings.attachment0
        })
    }

    /// The attachment the link ends at (an Attachment, or none).
    #[api(
        property = "Attachment1", get = attachment1, replicate, changed,
        reflect = property("Attachment1", Variant::Instance(None))
    )]
    pub fn set_attachment1(
        &mut self,
        attachment: Option<Handle<Object>>,
    ) -> Result<(), WorldError> {
        self.set("Attachment1", attachment.map(Handle::id), |settings| {
            &mut settings.attachment1
        })
    }

    /// Whether agents may cross it from either end.
    #[api(
        property = "IsBidirectional", get = is_bidirectional, replicate, changed,
        reflect = property("IsBidirectional", Variant::Bool(true))
    )]
    pub fn set_is_bidirectional(&mut self, on: bool) -> Result<(), WorldError> {
        self.set("IsBidirectional", on, |settings| {
            &mut settings.bidirectional
        })
    }
}
