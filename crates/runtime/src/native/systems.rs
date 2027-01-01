use std::collections::BTreeSet;

use super::params::{Access, Context};
use super::{App, AppError, IntoSystem, NativeSystem, Order, Result, Run, Stage, SystemId, params};

impl From<Stage> for Order {
    fn from(stage: Stage) -> Self {
        Order::stage(stage)
    }
}

impl Stage {
    pub fn after(self, id: &'static str) -> Order {
        Order::stage(self).after(id)
    }

    pub fn before(self, id: &'static str) -> Order {
        Order::stage(self).before(id)
    }
}

pub fn derived_id<S>() -> std::result::Result<SystemId, AppError> {
    let path = std::any::type_name::<S>();
    if path.contains("{{closure}}") || path.contains('<') || path.contains(' ') {
        return Err(AppError::BadId(path));
    }
    let dotted: String = path.replace("::", ".");
    SystemId::new(Box::leak(dotted.into_boxed_str()))
}

pub trait IntoSystems<Marker> {
    #[doc(hidden)]
    fn into_systems(self) -> std::result::Result<Vec<(SystemId, Vec<Access>, Run)>, AppError>;
}

#[doc(hidden)]
pub struct One;

#[doc(hidden)]
pub struct Many;

impl<P, S: IntoSystem<P> + 'static> IntoSystems<(One, P)> for S {
    fn into_systems(self) -> std::result::Result<Vec<(SystemId, Vec<Access>, Run)>, AppError> {
        let id = derived_id::<S>()?;
        let (access, run) = self.into_system();
        Ok(vec![(id, access, run)])
    }
}

macro_rules! many {
    ($(($system:ident, $marker:ident)),*) => {
        impl<$($system, $marker),*> IntoSystems<(Many, $($marker,)*)> for ($($system,)*)
        where
            $($system: IntoSystems<$marker>),*
        {
            #[allow(non_snake_case)]
            fn into_systems(self) -> std::result::Result<Vec<(SystemId, Vec<Access>, Run)>, AppError> {
                let ($($system,)*) = self;
                let mut all = Vec::new();
                $(all.extend($system.into_systems()?);)*
                Ok(all)
            }
        }
    };
}

many!((A, Ma), (B, Mb));
many!((A, Ma), (B, Mb), (C, Mc));
many!((A, Ma), (B, Mb), (C, Mc), (D, Md));
many!((A, Ma), (B, Mb), (C, Mc), (D, Md), (E, Me));
many!((A, Ma), (B, Mb), (C, Mc), (D, Md), (E, Me), (F, Mf));
many!(
    (A, Ma),
    (B, Mb),
    (C, Mc),
    (D, Md),
    (E, Me),
    (F, Mf),
    (G, Mg)
);
many!(
    (A, Ma),
    (B, Mb),
    (C, Mc),
    (D, Md),
    (E, Me),
    (F, Mf),
    (G, Mg),
    (H, Mh)
);

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Started(BTreeSet<String>);

const STARTED: &str = "asterune.Started";

impl App {
    pub fn add_systems<M>(
        &mut self,
        order: impl Into<Order>,
        systems: impl IntoSystems<M>,
    ) -> std::result::Result<&mut Self, AppError> {
        let order = order.into();
        for (id, access, run) in systems.into_systems()? {
            self.push_system(id, order.clone(), access, run)?;
        }
        Ok(self)
    }

    pub fn add_startup_systems<M>(
        &mut self,
        systems: impl IntoSystems<M>,
    ) -> std::result::Result<&mut Self, AppError> {
        if self.resources.get::<Started>().is_none() {
            self.resources.insert_snapshot(STARTED, Started::default());
        }
        for (id, mut access, mut run) in systems.into_systems()? {
            access.push(Access::Resource {
                id: std::any::TypeId::of::<Started>(),
                name: STARTED,
                write: true,
            });
            let once: Run = Box::new(move |context: &mut Context<'_>| -> Result {
                if record(context).0.contains(id.as_str()) {
                    return Ok(());
                }
                run(context)?;
                record(context).0.insert(id.as_str().to_owned());
                Ok(())
            });
            self.push_system(id, Order::stage(Stage::Events), access, once)?;
        }
        Ok(self)
    }

    pub(super) fn push_system(
        &mut self,
        id: SystemId,
        order: Order,
        access: Vec<Access>,
        run: Run,
    ) -> std::result::Result<(), AppError> {
        if self.systems.iter().any(|existing| existing.id == id)
            || self.chunks.iter().any(|chunk| chunk.id == id)
        {
            return Err(AppError::Duplicate(id));
        }
        params::check(id, &access)?;
        self.systems.push(NativeSystem {
            id,
            order,
            access,
            run,
            package: self.installing_package,
            core_script: self.installing_script,
        });
        Ok(())
    }
}

#[allow(clippy::mut_from_ref)]
fn record<'c>(context: &'c Context<'_>) -> &'c mut Started {
    // SAFETY: the startup system declared `Started` written, so nothing
    // else of it borrows the record; the system's own run is not holding
    // it across this call.
    let cell = context
        .resources()
        .cell::<Started>()
        .expect("add_startup_systems inserts the record");
    unsafe { &mut *cell }
}
