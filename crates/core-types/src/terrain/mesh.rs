use glam::Vec3;

pub const COLLIDER_SIZE: f32 = 16.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollisionMesh {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

impl CollisionMesh {
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    pub fn raycast(&self, origin: Vec3, direction: Vec3, max_distance: f32) -> Option<(f32, Vec3)> {
        let mut closest = max_distance;
        let mut normal = None;
        for triangle in &self.triangles {
            let [a, b, c] = triangle.map(|i| self.positions[i as usize]);
            let ab = b - a;
            let ac = c - a;
            let p = direction.cross(ac);
            let det = ab.dot(p);
            if det.abs() < 1e-8 {
                continue;
            }
            let inv = det.recip();
            let from = origin - a;
            let u = from.dot(p) * inv;
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let q = from.cross(ab);
            let v = direction.dot(q) * inv;
            if v < 0.0 || u + v > 1.0 {
                continue;
            }
            let distance = ac.dot(q) * inv;
            if distance >= 0.0 && distance <= closest {
                closest = distance;
                normal = Some(ab.cross(ac).normalize_or(Vec3::Y));
            }
        }
        normal.map(|normal| (closest, normal))
    }
}
