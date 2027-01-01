use glam::{IVec2, Vec2};
use rayon::prelude::*;

#[derive(Clone, Debug)]
pub(super) struct Grid {
    pub(super) corner: Vec2,
    pub(super) cell: f32,
    pub(super) size: IVec2,
    pub(super) values: Vec<f32>,
}

impl Grid {
    pub(super) fn new(
        corner: Vec2,
        cell: f32,
        size: IVec2,
        value: impl Fn(Vec2) -> f32 + Sync,
    ) -> Self {
        let mut grid = Self {
            corner,
            cell,
            size,
            values: Vec::new(),
        };
        grid.values = grid.each(|at, _| value(grid.place(at)));
        grid
    }

    pub(super) fn alike(&self, values: Vec<f32>) -> Self {
        Self { values, ..*self }
    }

    pub(super) fn each<T: Send>(&self, value: impl Fn(IVec2, usize) -> T + Sync) -> Vec<T> {
        let wide = self.size.x as usize;
        (0..wide * self.size.y as usize)
            .into_par_iter()
            .with_min_len(wide)
            .map(|index| value(self.at(index), index))
            .collect()
    }

    pub(super) fn at(&self, index: usize) -> IVec2 {
        let index = index as i32;
        IVec2::new(index % self.size.x, index / self.size.x)
    }

    pub(super) fn index(&self, at: IVec2) -> usize {
        (at.y * self.size.x + at.x) as usize
    }

    pub(super) fn get(&self, at: IVec2) -> f32 {
        self.values[self.index(at.clamp(IVec2::ZERO, self.size - 1))]
    }

    pub(super) fn holds(&self, at: IVec2) -> bool {
        at.cmpge(IVec2::ZERO).all() && at.cmplt(self.size).all()
    }

    pub(super) fn place(&self, at: IVec2) -> Vec2 {
        self.corner + at.as_vec2() * self.cell
    }

    pub(super) fn linear(&self, point: Vec2) -> f32 {
        let at = (point - self.corner) / self.cell;
        let low = at.floor();
        let t = at - low;
        let low = low.as_ivec2();
        let value = |x: i32, y: i32| self.get(low + IVec2::new(x, y));
        let near = value(0, 0) + (value(1, 0) - value(0, 0)) * t.x;
        let far = value(0, 1) + (value(1, 1) - value(0, 1)) * t.x;
        near + (far - near) * t.y
    }

    pub(super) fn smooth(&self, point: Vec2) -> f32 {
        let at = (point - self.corner) / self.cell;
        let low = at.floor();
        let t = at - low;
        let low = low.as_ivec2();
        let weights = |t: f32| {
            let u = 1.0 - t;
            [
                u * u * u / 6.0,
                (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
                (3.0 * u * u * u - 6.0 * u * u + 4.0) / 6.0,
                t * t * t / 6.0,
            ]
        };
        let (across, down) = (weights(t.x), weights(t.y));
        let mut sum = 0.0;
        for (y, wy) in (-1..).zip(down) {
            for (x, wx) in (-1..).zip(across) {
                sum += self.get(low + IVec2::new(x, y)) * wx * wy;
            }
        }
        sum
    }
}
