use glam::Vec3;

use super::TerrainMaterial;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundHit {
    pub distance: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub material: TerrainMaterial,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundSample {
    pub distance: f32,
    pub normal: Vec3,
    pub material: TerrainMaterial,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Floor {
    pub height: f32,
    pub normal: Vec3,
}
