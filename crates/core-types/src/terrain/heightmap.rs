use glam::Vec3;

use super::TerrainMaterial;

#[derive(Clone, Debug, PartialEq)]
pub struct Heightmap {
    pub width: u32,
    pub depth: u32,
    pub heights: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Colormap {
    pub width: u32,
    pub depth: u32,
    pub pixels: Vec<[u8; 3]>,
}

impl Heightmap {
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let algorithms = super::algorithms().ok_or("the terrain module is unavailable")?;
        (algorithms.decode_heightmap)(bytes)
    }

    pub fn sample(&self, u: f32, v: f32) -> f32 {
        let x = (u.clamp(0.0, 1.0) * (self.width - 1) as f32).max(0.0);
        let z = (v.clamp(0.0, 1.0) * (self.depth - 1) as f32).max(0.0);
        let (x0, z0) = (x.floor() as u32, z.floor() as u32);
        let (x1, z1) = ((x0 + 1).min(self.width - 1), (z0 + 1).min(self.depth - 1));
        let (tx, tz) = (x - x0 as f32, z - z0 as f32);
        let at = |x: u32, z: u32| self.heights[(z * self.width + x) as usize];
        let top = at(x0, z0) + (at(x1, z0) - at(x0, z0)) * tx;
        let bottom = at(x0, z1) + (at(x1, z1) - at(x0, z1)) * tx;
        top + (bottom - top) * tz
    }
}

impl Colormap {
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let algorithms = super::algorithms().ok_or("the terrain module is unavailable")?;
        (algorithms.decode_colormap)(bytes)
    }

    pub fn sample(&self, u: f32, v: f32) -> [u8; 3] {
        let x = ((u.clamp(0.0, 1.0) * self.width as f32) as u32).min(self.width - 1);
        let z = ((v.clamp(0.0, 1.0) * self.depth as f32) as u32).min(self.depth - 1);
        self.pixels[(z * self.width + x) as usize]
    }
}

#[derive(Clone, Debug)]
pub struct ImportOptions {
    pub min: Vec3,
    pub max: Vec3,
    pub material: TerrainMaterial,
}
