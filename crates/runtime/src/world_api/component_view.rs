macro_rules! component_view {
    ($read:ident, $write:ident, $component:ty, $class:literal, $get:ident, $get_mut:ident) => {
        $crate::world_api::component_view::component_view!($read, $write, $component, $class);

        impl $crate::world_api::WorldRead<'_> {
            #[doc = concat!("Reads the ", $class, " component through `handle`.")]
            pub fn $get<C: $crate::world_api::Class>(
                &self,
                handle: $crate::world_api::Handle<C>,
            ) -> Result<$read<'_>, $crate::world_api::WorldError> {
                let id = $crate::world_api::handle::resolve(self.world, handle)?;
                $read::of(self.world, id)
            }
        }

        impl $crate::world_api::WorldEdit<'_> {
            #[doc = concat!("Edits the ", $class, " component through `handle`.")]
            pub fn $get_mut<C: $crate::world_api::Class>(
                &mut self,
                handle: $crate::world_api::Handle<C>,
            ) -> Result<$write<'_>, $crate::world_api::WorldError> {
                let id = $crate::world_api::handle::resolve(self.world, handle)?;
                $read::of(self.world, id)?;
                Ok($write::unchecked(self.world, id))
            }
        }
    };
    ($read:ident, $write:ident, $component:ty, $class:literal) => {
        #[derive(Clone, Copy)]
        pub struct $read<'w> {
            pub(in crate::world_api) component: &'w $component,
            #[allow(dead_code)]
            pub(in crate::world_api) world: &'w crate::world::World,
            #[allow(dead_code)]
            pub(in crate::world_api) id: crate::instance::InstanceId,
        }

        impl<'w> $read<'w> {
            #[inline]
            #[doc(hidden)]
            pub fn of(
                world: &'w crate::world::World,
                id: crate::instance::InstanceId,
            ) -> Result<Self, $crate::world_api::WorldError> {
                match world.instances().component::<$component>(id) {
                    Some(component) => Ok(Self {
                        component,
                        world,
                        id,
                    }),
                    None => Err($crate::world_api::component_view::wrong(world, id, $class)),
                }
            }
        }

        pub struct $write<'w> {
            pub(in crate::world_api) world: &'w mut crate::world::World,
            pub(in crate::world_api) id: crate::instance::InstanceId,
        }

        impl<'w> $write<'w> {
            #[inline]
            #[doc(hidden)]
            pub fn unchecked(
                world: &'w mut crate::world::World,
                id: crate::instance::InstanceId,
            ) -> Self {
                Self { world, id }
            }

            #[inline]
            #[allow(dead_code)]
            pub(in crate::world_api) fn set<T: PartialEq>(
                &mut self,
                name: &'static str,
                value: T,
                field: impl FnOnce(&mut $component) -> &mut T,
            ) -> Result<(), $crate::world_api::WorldError> {
                let id = self.id;
                let Some(component) = self.world.instances_mut().component_mut::<$component>(id)
                else {
                    return Err($crate::world_api::component_view::wrong(
                        self.world, id, $class,
                    ));
                };
                let slot = field(component);
                if *slot != value {
                    *slot = value;
                    self.world.instances_mut().notify_changed(id, name);
                }
                Ok(())
            }
        }
    };
}
pub(crate) use component_view;

pub(crate) fn wrong(
    world: &crate::world::World,
    id: crate::instance::InstanceId,
    class: &'static str,
) -> super::WorldError {
    match world.node(id) {
        Some(node) => super::WorldError::WrongClass {
            expected: class,
            found: node.class.name(),
            id,
        },
        None => super::WorldError::Gone { class, id },
    }
}
