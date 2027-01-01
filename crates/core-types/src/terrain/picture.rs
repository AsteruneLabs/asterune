use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Picture {
    width: u32,
    depth: u32,
    heights: Arc<[f32]>,
    ranges: Arc<[Vec<(f32, f32)>]>,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        (self.width, self.depth) == (other.width, other.depth)
            && (Arc::ptr_eq(&self.heights, &other.heights) || self.heights == other.heights)
    }
}

impl Picture {
    pub fn new(width: u32, depth: u32, heights: Vec<f32>) -> Self {
        let whole = heights.len() == width as usize * depth as usize && !heights.is_empty();
        let (width, depth, heights) = if whole {
            (width, depth, heights)
        } else {
            (0, 0, Vec::new())
        };
        let mut ranges: Vec<Vec<(f32, f32)>> = Vec::new();
        let mut side = (width as usize, depth as usize);
        while side.0 > 1 || side.1 > 1 {
            let last = ranges.last();
            let finer = |x: usize, z: usize| {
                let at = z.min(side.1 - 1) * side.0 + x.min(side.0 - 1);
                last.map_or_else(|| (heights[at], heights[at]), |last| last[at])
            };
            let next = (side.0.div_ceil(2), side.1.div_ceil(2));
            let made = (0..next.0 * next.1).map(|at| {
                let (x, z) = (at % next.0 * 2, at / next.0 * 2);
                [finer(x + 1, z), finer(x, z + 1), finer(x + 1, z + 1)]
                    .into_iter()
                    .fold(finer(x, z), |a, b| (a.0.min(b.0), a.1.max(b.1)))
            });
            let made = made.collect();
            ranges.push(made);
            side = next;
        }
        Self {
            width,
            depth,
            heights: heights.into(),
            ranges: ranges.into(),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn depth(&self) -> u32 {
        self.depth
    }

    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    pub fn is_shared(&self) -> bool {
        Arc::strong_count(&self.heights) > 1
    }

    pub fn range(&self, low: (u32, u32), high: (u32, u32)) -> Option<(f32, f32)> {
        const MOST: u32 = 4;
        let end = (self.width.checked_sub(1)?, self.depth.checked_sub(1)?);
        let high = (high.0.min(end.0), high.1.min(end.1));
        let low = (low.0.min(high.0), low.1.min(high.1));
        let across = |level: u32| {
            ((high.0 >> level) - (low.0 >> level)).max((high.1 >> level) - (low.1 >> level))
        };
        let level = (0..=self.ranges.len() as u32)
            .find(|level| across(*level) < MOST)
            .unwrap_or(self.ranges.len() as u32);
        let wide = self.width.div_ceil(1 << level);
        let of = |x: u32, z: u32| {
            let at = (z * wide + x) as usize;
            match level {
                0 => (self.heights[at], self.heights[at]),
                _ => self.ranges[level as usize - 1][at],
            }
        };
        (low.1 >> level..=high.1 >> level)
            .flat_map(|z| (low.0 >> level..=high.0 >> level).map(move |x| (x, z)))
            .map(|(x, z)| of(x, z))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_bounds_enclose_all_samples() {
        let (width, depth) = (37u32, 21u32);
        let heights: Vec<f32> = (0..width * depth)
            .map(|at| ((at * 7919) % 1013) as f32 - 400.0)
            .collect();
        let picture = Picture::new(width, depth, heights.clone());
        for index in 0..600u32 {
            let low = (index * 13 % width, index * 7 % depth);
            let high = (low.0 + index % 23, low.1 + index % 11);
            let (bottom, top) = picture.range(low, high).unwrap();
            let within = (low.1..=high.1.min(depth - 1))
                .flat_map(|z| (low.0..=high.0.min(width - 1)).map(move |x| (x, z)))
                .map(|(x, z)| heights[(z * width + x) as usize]);
            let (least, most) = within.fold((f32::MAX, f32::MIN), |(least, most), height| {
                (least.min(height), most.max(height))
            });
            assert!(bottom <= least && top >= most, "{low:?} to {high:?}");
            if high.0 - low.0 < 4 && high.1 - low.1 < 4 {
                assert_eq!((bottom, top), (least, most), "{low:?} to {high:?}");
            }
        }
        assert_eq!(Picture::new(0, 0, Vec::new()).range((0, 0), (3, 3)), None);
    }
}
