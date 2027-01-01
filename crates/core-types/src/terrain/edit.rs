use glam::Vec3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edited {
    pub tiles: usize,
    pub area: Option<(Vec3, Vec3)>,
}

impl Edited {
    pub fn add(&mut self, min: Vec3, max: Vec3) {
        self.tiles += 1;
        self.widen(min, max);
    }

    pub fn join(&mut self, other: Self) {
        self.tiles += other.tiles;
        if let Some((min, max)) = other.area {
            self.widen(min, max);
        }
    }

    fn widen(&mut self, min: Vec3, max: Vec3) {
        self.area = Some(
            self.area
                .map_or((min, max), |(low, high)| (low.min(min), high.max(max))),
        );
    }
}
