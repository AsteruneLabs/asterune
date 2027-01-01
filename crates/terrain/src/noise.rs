use glam::{IVec3, Vec2, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct Noise {
    seed: u32,
}

const LANES: usize = 32;
const ROUND: [[i32; LANES]; 3] = {
    let mut round = [[0; LANES]; 3];
    let mut lane = 0;
    while lane < 27 {
        let at = lane as i32;
        round[0][lane] = at % 3 - 1;
        round[1][lane] = at / 3 % 3 - 1;
        round[2][lane] = at / 9 - 1;
        lane += 1;
    }
    round
};

#[inline(always)]
fn mix(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    h
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self {
            seed: mix(seed ^ 0x9e37_79b9),
        }
    }

    pub fn layer(self, index: u32) -> Self {
        Self {
            seed: mix(self.seed ^ index.wrapping_mul(0x85eb_ca6b)),
        }
    }

    #[inline(always)]
    fn hash2(self, x: i32, y: i32) -> u32 {
        mix(self.seed ^ (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1))
    }

    #[inline(always)]
    fn hash3(self, x: i32, y: i32, z: i32) -> u32 {
        mix(self.hash2(x, y) ^ (z as u32).wrapping_mul(0xd3a2_646c))
    }

    pub fn value2(self, x: i32, y: i32) -> f32 {
        (self.hash2(x, y) & 0x00ff_ffff) as f32 / 16_777_216.0
    }

    fn gradient2(self, x: i32, y: i32) -> Vec2 {
        let angle = self.value2(x, y) * std::f32::consts::TAU;
        Vec2::new(angle.cos(), angle.sin())
    }

    #[inline(always)]
    fn gradient3(self, x: i32, y: i32, z: i32) -> Vec3 {
        const DIRECTIONS: [Vec3; 12] = [
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(-1.0, -1.0, 0.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(0.0, 1.0, 1.0),
            Vec3::new(0.0, -1.0, 1.0),
            Vec3::new(0.0, 1.0, -1.0),
            Vec3::new(0.0, -1.0, -1.0),
        ];
        DIRECTIONS[(self.hash3(x, y, z) % 12) as usize]
    }

    pub fn perlin2(self, p: Vec2) -> f32 {
        let cell = p.floor();
        let (ix, iy) = (cell.x as i32, cell.y as i32);
        let f = p - cell;
        let dot = |dx: i32, dy: i32| {
            self.gradient2(ix + dx, iy + dy)
                .dot(f - Vec2::new(dx as f32, dy as f32))
        };
        let (u, v) = (fade(f.x), fade(f.y));
        let a = dot(0, 0) + (dot(1, 0) - dot(0, 0)) * u;
        let b = dot(0, 1) + (dot(1, 1) - dot(0, 1)) * u;
        (a + (b - a) * v) * 1.414
    }

    #[inline(always)]
    pub fn perlin3(self, p: Vec3) -> f32 {
        let cell = p.floor();
        let (ix, iy, iz) = (cell.x as i32, cell.y as i32, cell.z as i32);
        let f = p - cell;
        let dot = |dx: i32, dy: i32, dz: i32| {
            self.gradient3(ix + dx, iy + dy, iz + dz)
                .dot(f - Vec3::new(dx as f32, dy as f32, dz as f32))
        };
        let (u, v, w) = (fade(f.x), fade(f.y), fade(f.z));
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let x00 = lerp(dot(0, 0, 0), dot(1, 0, 0), u);
        let x10 = lerp(dot(0, 1, 0), dot(1, 1, 0), u);
        let x01 = lerp(dot(0, 0, 1), dot(1, 0, 1), u);
        let x11 = lerp(dot(0, 1, 1), dot(1, 1, 1), u);
        lerp(lerp(x00, x10, v), lerp(x01, x11, v), w)
    }

    pub fn fbm2(self, p: Vec2, octaves: u32) -> f32 {
        let mut sum = 0.0;
        let mut amplitude = 1.0;
        let mut frequency = 1.0;
        let mut total = 0.0;
        for octave in 0..octaves {
            sum += self.layer(octave).perlin2(p * frequency) * amplitude;
            total += amplitude;
            amplitude *= 0.5;
            frequency *= 2.03;
        }
        sum / total
    }

    pub fn ridged2(self, p: Vec2, octaves: u32) -> f32 {
        let mut sum = 0.0;
        let mut amplitude = 1.0;
        let mut frequency = 1.0;
        let mut total = 0.0;
        let mut weight = 1.0;
        for octave in 0..octaves {
            let ridge = 1.0 - self.layer(octave + 17).perlin2(p * frequency).abs();
            let ridge = ridge * ridge * weight;
            weight = (ridge * 1.6).clamp(0.0, 1.0);
            sum += ridge * amplitude;
            total += amplitude;
            amplitude *= 0.5;
            frequency *= 2.1;
        }
        sum / total
    }

    #[inline(always)]
    pub fn cell3(self, p: Vec3) -> (f32, Vec3, u32) {
        let cell = p.floor().as_ivec3();
        let (mut hashes, mut squares) = ([0; LANES], [0; LANES]);
        let part = |hash: u32, shift: u32| (hash >> shift & 0x3ff) as i32 as f32 / 1024.0;
        for lane in 0..LANES {
            let (x, y) = (cell.x + ROUND[0][lane], cell.y + ROUND[1][lane]);
            let z = cell.z + ROUND[2][lane];
            let hash = self.hash3(x, y, z);
            let across = p.x - x as f32 - part(hash, 0);
            let up = p.y - y as f32 - part(hash, 10);
            let along = p.z - z as f32 - part(hash, 20);
            hashes[lane] = hash;
            squares[lane] = (across * across + up * up + along * along).to_bits() as i32;
        }
        squares[27..].fill(i32::MAX);
        let least = |squares: &[i32; LANES]| squares.iter().fold(i32::MAX, |a, b| a.min(*b));
        let first = least(&squares);
        let nearest = squares.iter().position(|at| *at == first).unwrap_or(0);
        squares[nearest] = i32::MAX;
        let second = least(&squares);
        let hash = hashes[nearest];
        let at = cell + IVec3::from_array(ROUND.map(|round| round[nearest]));
        let within = Vec3::new(part(hash, 0), part(hash, 10), part(hash, 20));
        let root = |bits: i32| f32::from_bits(bits as u32).sqrt();
        (
            root(second) - root(first),
            p - at.as_vec3() - within,
            mix(hash),
        )
    }

    pub fn cells2(self, p: Vec2, jitter: f32) -> [(f32, (i32, i32)); 2] {
        let cell = p.floor();
        let (ix, iy) = (cell.x as i32, cell.y as i32);
        let mut best = [(f32::MAX, (0, 0)); 2];
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (cx, cy) = (ix + dx, iy + dy);
                let offset = Vec2::new(self.layer(1).value2(cx, cy), self.layer(2).value2(cx, cy))
                    * jitter
                    + Vec2::splat((1.0 - jitter) * 0.5);
                let point = Vec2::new(cx as f32, cy as f32) + offset;
                let distance = point.distance(p);
                if distance < best[0].0 {
                    best[1] = best[0];
                    best[0] = (distance, (cx, cy));
                } else if distance < best[1].0 {
                    best[1] = (distance, (cx, cy));
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_selects_nearest_neighbor() {
        let noise = Noise::new(11);
        for step in 0..4000 {
            let part = |k: u32| noise.layer(k).value2(step, 3) * 40.0 - 20.0;
            let p = Vec3::new(part(1), part(2), part(3));
            let mut near = Vec::new();
            for step in 0..27 {
                let at = p.floor().as_ivec3() + IVec3::new(step % 3, step / 3 % 3, step / 9) - 1;
                let hash = noise.hash3(at.x, at.y, at.z);
                let part = |shift: u32| (hash >> shift & 0x3ff) as f32 / 1024.0;
                let away = p - at.as_vec3() - Vec3::new(part(0), part(10), part(20));
                near.push((away.length_squared(), away, mix(hash)));
            }
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            let inside = near[1].0.sqrt() - near[0].0.sqrt();
            assert_eq!(noise.cell3(p), (inside, near[0].1, near[0].2), "{p}");
        }
    }

    #[test]
    fn noise_is_deterministic_and_bounded() {
        let a = Noise::new(7);
        let b = Noise::new(7);
        let c = Noise::new(8);
        let mut differs = false;
        for i in 0..200 {
            let p = Vec2::new(i as f32 * 0.37, i as f32 * 0.11);
            let value = a.fbm2(p, 5);
            assert_eq!(value, b.fbm2(p, 5));
            assert!(value.abs() <= 1.2, "{value}");
            differs |= value != c.fbm2(p, 5);
            let ridge = a.ridged2(p, 4);
            assert!((0.0..=1.0).contains(&ridge));
            let solid = a.perlin3(Vec3::new(p.x, p.y, i as f32 * 0.07));
            assert!(solid.abs() <= 1.5);
        }
        assert!(differs, "another seed is another field");
    }
}
