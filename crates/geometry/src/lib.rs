pub mod bake_maps;
pub mod baked;
pub mod boolean;
pub mod bvh;
pub mod curve;
pub mod fracture;
pub mod lightmap;
pub mod mesh;
pub mod primitive;
pub mod sweep;
pub mod uv;

pub use baked::{BakedGeometry, decode_mesh, encode_mesh, is_current_encoding, mesh_key};
pub use boolean::{BooleanOp, boolean, slice};
pub use curve::{Curve, CurveKind, CurvePoint, CurveSample, CurveTable};
pub use mesh::{BakedMesh, Corner, EdgeKey, EdgeMap, EditableMesh, Face, RenderVertex, Section};
pub use primitive::{Shape, UV_TILE, part_mesh};
pub use sweep::{Sweep, SweepProfile, sweep};
pub use uv::{Align, CornerRef, UvChannel};

pub const EPSILON: f32 = 1.0e-3;

pub const EPSILON_SQUARED: f32 = EPSILON * EPSILON;

#[cfg(test)]
mod tests;
