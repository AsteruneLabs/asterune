use std::any::TypeId;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use super::{AppError, Resources, SystemId};
use crate::world::World;
use crate::world_api::{WorldEdit, WorldRead};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Nothing,
    Scene {
        write: bool,
    },
    Resource {
        id: TypeId,
        name: &'static str,
        write: bool,
    },
}

pub struct Context<'w> {
    world: *mut World,
    drawing: bool,
    resources: *const Resources,
    marker: PhantomData<(&'w mut World, &'w Resources)>,
}

impl<'w> Context<'w> {
    pub(crate) fn new(world: &'w mut World, resources: &'w Resources, drawing: bool) -> Self {
        Self {
            world,
            drawing,
            resources,
            marker: PhantomData,
        }
    }
}

/// A system parameter.
///
/// # Safety
///
/// `access` must name everything `fetch` borrows, so that [`check`] can
/// refuse a system whose parameters overlap.
pub unsafe trait SystemParam: Sized {
    type Item<'c>: SystemParam;

    type State: Send + Sync + 'static;

    fn init() -> Self::State;

    fn access() -> Access;

    fn prepare(_scene: &WorldRead<'_>, _state: &mut Self::State) {}

    /// # Safety
    ///
    /// The caller fetches only parameters whose access [`check`] passed
    /// together, while `context` is alive.
    unsafe fn fetch<'c>(context: &'c Context<'_>, state: &'c mut Self::State) -> Self::Item<'c>;
}

impl Context<'_> {
    pub(crate) fn resources(&self) -> &Resources {
        // SAFETY: the resources outlive the context.
        unsafe { &*self.resources }
    }

    /// The scene, shared, for [`SystemParam::prepare`].
    ///
    /// # Safety
    ///
    /// No parameter of the running system is fetched yet.
    pub(crate) unsafe fn scene(&self) -> WorldRead<'_> {
        WorldRead::new(unsafe { &*self.world }).drawing(self.drawing)
    }
}

pub(crate) fn check(system: SystemId, access: &[Access]) -> Result<(), AppError> {
    for (index, one) in access.iter().enumerate() {
        for other in &access[..index] {
            let clash = match (one, other) {
                (Access::Scene { write: a }, Access::Scene { write: b }) => {
                    (*a || *b).then(|| "it borrows the scene twice, once to change it".to_owned())
                }
                (
                    Access::Resource {
                        id: a,
                        name,
                        write: wa,
                    },
                    Access::Resource {
                        id: b, write: wb, ..
                    },
                ) if a == b && (*wa || *wb) => {
                    Some(format!("it borrows {name} twice, once to change it"))
                }
                _ => None,
            };
            if let Some(reason) = clash {
                return Err(AppError::Conflict { system, reason });
            }
        }
    }
    Ok(())
}

pub struct Res<'c, T: 'static> {
    value: &'c T,
}

pub struct ResMut<'c, T: 'static> {
    value: &'c mut T,
}

impl<T> Deref for Res<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value
    }
}

impl<T> Deref for ResMut<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value
    }
}

impl<T> DerefMut for ResMut<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value
    }
}

fn missing<T>() -> ! {
    panic!(
        "{} is not a resource of this app",
        std::any::type_name::<T>()
    )
}

unsafe impl<T: Send + Sync + 'static> SystemParam for Res<'_, T> {
    type Item<'c> = Res<'c, T>;

    type State = ();

    fn init() {}

    fn access() -> Access {
        Access::Resource {
            id: TypeId::of::<T>(),
            name: std::any::type_name::<T>(),
            write: false,
        }
    }

    unsafe fn fetch<'c>(context: &'c Context<'_>, _: &'c mut ()) -> Res<'c, T> {
        // SAFETY: by the trait's contract nothing else borrows this
        // resource mutably while the system runs.
        let resources = unsafe { &*context.resources };
        Res {
            value: resources.get::<T>().unwrap_or_else(|| missing::<T>()),
        }
    }
}

unsafe impl<T: Send + Sync + 'static> SystemParam for ResMut<'_, T> {
    type Item<'c> = ResMut<'c, T>;

    type State = ();

    fn init() {}

    fn access() -> Access {
        Access::Resource {
            id: TypeId::of::<T>(),
            name: std::any::type_name::<T>(),
            write: true,
        }
    }

    unsafe fn fetch<'c>(context: &'c Context<'_>, _: &'c mut ()) -> ResMut<'c, T> {
        // SAFETY: this is the system's only borrow of this resource, and each
        // resource is in a cell of its own, so it aliases no other parameter.
        let resources = unsafe { &*context.resources };
        let value = resources.cell::<T>().unwrap_or_else(|| missing::<T>());
        ResMut {
            value: unsafe { &mut *value },
        }
    }
}

unsafe impl SystemParam for WorldRead<'_> {
    type Item<'c> = WorldRead<'c>;

    type State = ();

    fn init() {}

    fn access() -> Access {
        Access::Scene { write: false }
    }

    unsafe fn fetch<'c>(context: &'c Context<'_>, _: &'c mut ()) -> WorldRead<'c> {
        // SAFETY: nothing borrows the scene mutably beside this.
        WorldRead::new(unsafe { &*context.world }).drawing(context.drawing)
    }
}

unsafe impl SystemParam for WorldEdit<'_> {
    type Item<'c> = WorldEdit<'c>;

    type State = ();

    fn init() {}

    fn access() -> Access {
        Access::Scene { write: true }
    }

    unsafe fn fetch<'c>(context: &'c Context<'_>, _: &'c mut ()) -> WorldEdit<'c> {
        // SAFETY: this is the system's only borrow of the scene.
        WorldEdit::new(unsafe { &mut *context.world }).drawing(context.drawing)
    }
}
