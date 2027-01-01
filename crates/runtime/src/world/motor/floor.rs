use glam::{Quat, Vec3};

#[derive(Clone, Copy)]
pub(super) struct FloorContact {
    pub(super) height: f32,
    pub(super) normal: Vec3,
    pub(super) object: Option<u64>,
    pub(super) part_position: Vec3,
    pub(super) part_rotation: Quat,
}
