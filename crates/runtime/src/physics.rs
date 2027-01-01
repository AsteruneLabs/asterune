mod assemblies;
mod bindings;
#[doc(hidden)]
pub mod constants;
#[doc(hidden)]
pub mod data;
pub(crate) mod mesh;
pub mod scene;

mod backend;

pub use assemblies::{AssemblyInfo, AssemblyPartSet, MovingAssemblyStage, PhysicalLink};
pub(crate) use assemblies::{
    assembly_fingerprint, build_assemblies, patch_assemblies, update_network_owners,
};

pub use self::backend::start_physics_workers;
#[doc(hidden)]
pub use self::backend::{BodyState, PhysicsBackend, PhysicsFactory};
pub(crate) use self::backend::{enabled, new_physics_world};
pub(crate) use self::bindings::PhysicsBindings;
pub(crate) use self::constants::DEFAULT_WATER_VISCOSITY;
pub(crate) use self::data::{
    ConstraintBinding, ConstraintReading, PartLinkBinding, PhysicsTuning, QueuedImpulse,
};
pub use self::data::{ContactGeometry, PartContactEvent, PartContactState};

pub const IMPACT_FLOOR: f32 = 1.0;
pub(crate) use self::mesh::GeometryColliders;
#[doc(hidden)]
pub use self::mesh::{ResolvedShape, collider_shape, mesh_collider};
pub use self::scene::{BodyDesc, ColliderDesc, Element, PhysicsScene};
