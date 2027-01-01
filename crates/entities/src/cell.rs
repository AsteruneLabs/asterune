use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Cell {
    pub x: i32,
    pub z: i32,
}

impl Cell {
    pub const NONE: Cell = Cell {
        x: i32::MIN,
        z: i32::MIN,
    };

    pub const fn new(x: i32, z: i32) -> Cell {
        Cell { x, z }
    }

    #[inline]
    pub fn of(position: Vec3, size: f32) -> Cell {
        let inverse = 1.0 / size;
        Cell {
            x: floor(position.x * inverse),
            z: floor(position.z * inverse),
        }
    }

    pub fn is_none(self) -> bool {
        self == Cell::NONE
    }

    pub fn bounds(self, size: f32) -> (glam::Vec2, glam::Vec2) {
        let min = glam::Vec2::new(self.x as f32 * size, self.z as f32 * size);
        (min, min + glam::Vec2::splat(size))
    }
}

#[inline(always)]
fn floor(v: f32) -> i32 {
    let truncated = v as i32;
    truncated.saturating_sub(i32::from((truncated as f32) > v))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Region {
    #[default]
    All,
    Cells(Vec<Cell>),
    Near {
        centre: Vec3,
        radius: f32,
    },
}

impl Region {
    pub fn admits(&self, cell: Cell, size: f32) -> bool {
        match self {
            Region::All => true,
            Region::Cells(cells) => cells.contains(&cell),
            Region::Near { centre, radius } => {
                if cell.is_none() || size <= 0.0 {
                    return false;
                }
                let (min, max) = cell.bounds(size);
                let point = glam::Vec2::new(centre.x, centre.z);
                let nearest = point.clamp(min, max);
                nearest.distance_squared(point) <= radius * radius
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_indices_match_floor_division() {
        for v in [
            -128.0f32,
            -64.5,
            -64.0,
            -63.9,
            -0.5,
            -0.0,
            0.0,
            0.5,
            63.9,
            64.0,
            1e9,
            -1e9,
            i32::MIN as f32,
            i32::MAX as f32,
            f32::NEG_INFINITY,
            f32::INFINITY,
            f32::NAN,
        ] {
            assert_eq!(floor(v), v.floor() as i32, "{v}");
        }
        assert_eq!(Cell::of(Vec3::new(-0.1, 0.0, 64.0), 64.0), Cell::new(-1, 1));
    }
}
