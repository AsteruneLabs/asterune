use glam::{IVec3, Vec3};

use super::tiles::BRICK_CELLS;

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainRegion {
    pub level: usize,
    pub size: IVec3,
    pub distance: Vec<f32>,
    pub material: Vec<u8>,
}

impl TerrainRegion {
    pub fn cell(&self) -> f32 {
        BRICK_CELLS[self.level]
    }

    pub fn span(&self) -> Vec3 {
        (self.size - 1).as_vec3() * self.cell()
    }

    pub fn is_empty(&self) -> bool {
        self.distance.iter().all(|distance| *distance >= 0.0)
    }

    pub fn index(&self, at: IVec3) -> usize {
        ((at.y * self.size.z + at.z) * self.size.x + at.x) as usize
    }

    fn rearranged(&self, size: IVec3, from: impl Fn(IVec3) -> IVec3) -> Self {
        let mut out = Self {
            level: self.level,
            size,
            distance: Vec::with_capacity(self.distance.len()),
            material: Vec::with_capacity(self.material.len()),
        };
        for y in 0..size.y {
            for z in 0..size.z {
                for x in 0..size.x {
                    let index = self.index(from(IVec3::new(x, y, z)));
                    out.distance.push(self.distance[index]);
                    out.material.push(self.material[index]);
                }
            }
        }
        out
    }

    pub fn rotated(&self, turns: i32) -> Self {
        let last = self.size - 1;
        let turned = IVec3::new(self.size.z, self.size.y, self.size.x);
        match turns.rem_euclid(4) {
            1 => self.rearranged(turned, |at| IVec3::new(last.x - at.z, at.y, at.x)),
            2 => self.rearranged(self.size, |at| {
                IVec3::new(last.x - at.x, at.y, last.z - at.z)
            }),
            3 => self.rearranged(turned, |at| IVec3::new(at.z, at.y, last.z - at.x)),
            _ => self.clone(),
        }
    }

    pub fn mirrored(&self, axis: usize) -> Self {
        self.rearranged(self.size, |mut at| {
            at[axis] = self.size[axis] - 1 - at[axis];
            at
        })
    }
}
