use std::cmp::Ordering;
use std::collections::BinaryHeap;

use glam::IVec2;

use super::grid::Grid;
use crate::noise::Noise;

pub(super) const ROUND: [IVec2; 8] = [
    IVec2::new(1, 0),
    IVec2::new(1, 1),
    IVec2::new(0, 1),
    IVec2::new(-1, 1),
    IVec2::new(-1, 0),
    IVec2::new(-1, -1),
    IVec2::new(0, -1),
    IVec2::new(1, -1),
];

pub(super) fn far(step: usize) -> f32 {
    if step.is_multiple_of(2) {
        1.0
    } else {
        std::f32::consts::SQRT_2
    }
}

struct Next {
    height: f32,
    index: u32,
}

impl PartialEq for Next {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Next {}

impl PartialOrd for Next {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Next {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .height
            .total_cmp(&self.height)
            .then(other.index.cmp(&self.index))
    }
}

pub(super) fn filled(heights: &Grid, sea: f32, rise: f32) -> Vec<f32> {
    let noise = Noise::new(0);
    let mut out = heights.values.clone();
    let mut done = vec![false; out.len()];
    let mut next = BinaryHeap::new();
    for (index, height) in heights.values.iter().enumerate() {
        let at = heights.at(index);
        let edge = at.cmpeq(IVec2::ZERO).any() || at.cmpeq(heights.size - 1).any();
        if edge || *height <= sea {
            done[index] = true;
            next.push(Next {
                height: *height,
                index: index as u32,
            });
        }
    }
    while let Some(Next { height, index }) = next.pop() {
        let at = heights.at(index as usize);
        for step in ROUND {
            let beside = at + step;
            if !heights.holds(beside) {
                continue;
            }
            let beside = heights.index(beside);
            if done[beside] {
                continue;
            }
            done[beside] = true;
            let uneven = 0.1 + 1.8 * noise.value2(beside as i32, 0);
            out[beside] = out[beside].max(height + rise * uneven);
            next.push(Next {
                height: out[beside],
                index: beside as u32,
            });
        }
    }
    out
}

pub(super) struct Drainage {
    pub(super) into: Vec<u32>,
    pub(super) away: Vec<f32>,
    pub(super) order: Vec<u32>,
    pub(super) area: Vec<f32>,
}

impl Drainage {
    pub(super) fn of(heights: &Grid, sea: f32, waver: Option<u32>) -> Self {
        let noise = Noise::new(waver.unwrap_or(0));
        let ways = heights.each(|at, index| {
            let height = heights.values[index];
            let edge = at.cmpeq(IVec2::ZERO).any() || at.cmpeq(heights.size - 1).any();
            let mut best = (index as u32, 0.0);
            if edge || height <= sea {
                return best;
            }
            let mut steepest = 0.0;
            for (step, way) in ROUND.into_iter().enumerate() {
                let beside = heights.index(at + way);
                let mut fall = (height - heights.values[beside]) / far(step);
                if fall > 0.0 && waver.is_some() {
                    fall *= 0.7 + 0.6 * noise.value2(index as i32, step as i32);
                }
                if fall > steepest {
                    steepest = fall;
                    best = (beside as u32, far(step) * heights.cell);
                }
            }
            best
        });
        let (into, away): (Vec<u32>, Vec<f32>) = ways.into_iter().unzip();
        let mut starts = vec![0u32; into.len() + 1];
        for (index, to) in into.iter().enumerate() {
            if *to as usize != index {
                starts[*to as usize + 1] += 1;
            }
        }
        for at in 1..starts.len() {
            starts[at] += starts[at - 1];
        }
        let mut givers = vec![0u32; starts[into.len()] as usize];
        let mut filled = starts.clone();
        let mut order = Vec::with_capacity(into.len());
        for (index, to) in into.iter().enumerate() {
            if *to as usize == index {
                order.push(index as u32);
            } else {
                let slot = &mut filled[*to as usize];
                givers[*slot as usize] = index as u32;
                *slot += 1;
            }
        }
        let mut at = 0;
        while at < order.len() {
            let index = order[at] as usize;
            order.extend_from_slice(&givers[starts[index] as usize..starts[index + 1] as usize]);
            at += 1;
        }
        let mut area = vec![heights.cell * heights.cell; into.len()];
        for index in order.iter().rev() {
            let index = *index as usize;
            let to = into[index] as usize;
            if to != index {
                area[to] += area[index];
            }
        }
        Self {
            into,
            away,
            order,
            area,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec2;

    fn bowl() -> Grid {
        let mut bowl = Grid::new(Vec2::ZERO, 2.0, IVec2::splat(11), |at| {
            let out = (at / 2.0 - 5.0).abs().max_element();
            if out >= 5.0 {
                0.0
            } else if out >= 4.0 {
                5.0
            } else {
                1.0
            }
        });
        let notch = bowl.index(IVec2::new(9, 5));
        bowl.values[notch] = 3.0;
        bowl
    }

    #[test]
    fn hollow_fills_to_lowest_rim() {
        let bowl = bowl();
        let brims = filled(&bowl, f32::MIN, 0.0);
        assert_eq!(brims[bowl.index(IVec2::new(3, 4))], 3.0);
        assert_eq!(brims[bowl.index(IVec2::new(5, 1))], 5.0);
        assert_eq!(brims[bowl.index(IVec2::new(0, 5))], 0.0);
    }

    #[test]
    fn filled_hollow_drains_through_notch() {
        let mut bowl = bowl();
        bowl.values = filled(&bowl, f32::MIN, 1e-3);
        let drainage = Drainage::of(&bowl, f32::MIN, Some(3));
        let through = drainage.area[bowl.index(IVec2::new(9, 5))];
        assert!(through >= 50.0 * 4.0, "{through}");
        let mut seen = vec![false; bowl.values.len()];
        for index in &drainage.order {
            let into = drainage.into[*index as usize];
            assert!(into == *index || seen[into as usize]);
            seen[*index as usize] = true;
        }
        assert!(seen.into_iter().all(|seen| seen));
    }
}
