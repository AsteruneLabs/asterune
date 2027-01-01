use asterune_terrain::surface::SurfaceMesh;
use glam::{Vec2, Vec3};

const WAYS: usize = 8;
const SLIVER: f32 = 0.1;
const OVERHANGS: f32 = f32::MAX;

fn way(index: usize) -> Vec2 {
    Vec2::from_angle(index as f32 * std::f32::consts::TAU / WAYS as f32)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Lean([f32; WAYS]);

impl Lean {
    pub(super) fn of(mesh: &SurfaceMesh) -> Self {
        let ways: [Vec2; WAYS] = std::array::from_fn(way);
        let fine: Vec<Vec3> = mesh.vertices.iter().map(|vertex| vertex.cells()).collect();
        let coarse: Vec<Vec3> = mesh.vertices.iter().map(|v| v.settled_cells()).collect();
        let mut steepest = [f32::NEG_INFINITY; WAYS];
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(usize::from);
            for places in [&fine, &coarse] {
                let normal = (places[b] - places[a]).cross(places[c] - places[a]);
                if normal.length() < SLIVER {
                    continue;
                }
                if normal.y <= 1e-4 * normal.length() {
                    return Self([OVERHANGS; WAYS]);
                }
                let fall = Vec2::new(normal.x, normal.z) / normal.y;
                for (steepest, way) in steepest.iter_mut().zip(&ways) {
                    *steepest = steepest.max(fall.dot(*way));
                }
            }
        }
        Self(steepest)
    }

    pub(super) fn is_lit(&self, light: Vec3) -> bool {
        let across = Vec2::new(light.x, light.z);
        let length = across.length();
        if light.y >= 0.0 {
            return false;
        }
        let turn = across.y.atan2(across.x) / std::f32::consts::TAU * WAYS as f32;
        let turn = turn.rem_euclid(WAYS as f32);
        let first = turn as usize % WAYS;
        let step = std::f32::consts::TAU / WAYS as f32;
        let part = turn.fract() * step;
        let (near, far) = ((step - part).sin() / step.sin(), part.sin() / step.sin());
        let steepest = self.0[first] * near + self.0[(first + 1) % WAYS] * far;
        steepest.max(0.0) * 1.15 + 0.03 < -light.y / length.max(1e-6)
    }
}

#[cfg(test)]
mod tests {
    use asterune_core_types::terrain::field::TerrainField;
    use asterune_core_types::terrain::tiles::{HeightSample, HeightTile, TILE_SIDE, Tile, TileKey};
    use asterune_terrain::surface::{ChunkId, mesh_chunk};
    use glam::IVec3;

    use super::*;

    fn ground(height: impl Fn(f32, f32) -> f32) -> TerrainField {
        let mut field = TerrainField::new();
        for (z, x) in [(-1, -1), (-1, 0), (0, -1), (0, 0)] {
            let mut tile = HeightTile::empty();
            for index in 0..(TILE_SIDE * TILE_SIDE) {
                let at = |tile: i32, local: i32| (tile * TILE_SIDE + local) as f32;
                let height = height(at(x, index % TILE_SIDE), at(z, index / TILE_SIDE));
                let sample = HeightSample {
                    height,
                    ..HeightSample::NONE
                };
                tile.set(index as usize, sample);
            }
            tile.settle();
            field.put(
                TileKey::Height { z, x },
                Some(Tile::Height(tile.into())),
                None,
            );
        }
        field
    }

    fn sun(degrees: f32, turn: f32) -> Vec3 {
        let (rise, across) = degrees.to_radians().sin_cos();
        let way = Vec2::from_angle(turn) * across;
        Vec3::new(way.x, -rise, way.y)
    }

    #[test]
    fn slope_lighting_respects_surface_angle() {
        let mesh = mesh_chunk(&ground(|x, _| 8.0 - x * 0.5), ChunkId::new(1, IVec3::ZERO));
        assert!(!mesh.is_empty());
        let lean = Lean::of(&mesh);
        assert!(lean.is_lit(sun(36.0, 0.0)));
        assert!(!lean.is_lit(sun(25.0, 0.0)), "it lies along the slope");
        assert!(lean.is_lit(sun(5.0, std::f32::consts::PI)), "it meets it");
        assert!(!lean.is_lit(sun(-20.0, 0.0)), "it comes from below");
    }

    #[test]
    fn lit_terrain_excludes_backfaces() {
        let hills = ground(|x, z| (x * 0.31).sin() * 2.0 + (z * 0.23 + x * 0.1).cos() * 1.5 + 8.0);
        let mesh = mesh_chunk(&hills, ChunkId::new(1, IVec3::ZERO));
        let lean = Lean::of(&mesh);
        let away = |light: Vec3| {
            mesh.indices.as_chunks::<3>().0.iter().any(|triangle| {
                let [a, b, c] = triangle.map(|at| mesh.vertices[usize::from(at)].cells());
                let normal = (b - a).cross(c - a);
                normal.length() > SLIVER && normal.dot(light) > 0.0
            })
        };
        let (mut lit, mut dark) = (0, 0);
        for step in 0..2000 {
            let light = sun(10.0 + (step % 80) as f32, step as f32 * 0.37);
            if lean.is_lit(light) {
                assert!(!away(light), "{light}");
                lit += 1;
            } else {
                dark += 1;
            }
        }
        assert!(lit > 400 && dark > 400, "{lit} lit, {dark} not");
    }
}
