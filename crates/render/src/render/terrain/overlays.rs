use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainBrushOverlay {
    pub center: Vec3,
    pub radius: f32,
    pub half_height: f32,
    pub shape: u32,
    pub falloff: f32,
    pub strength: f32,
    pub color: [f32; 3],
    pub yaw: f32,
    pub grid: bool,
    pub ground: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainRegionOverlay {
    pub min: Vec3,
    pub max: Vec3,
    pub color: [f32; 4],
    pub level: Option<f32>,
}
