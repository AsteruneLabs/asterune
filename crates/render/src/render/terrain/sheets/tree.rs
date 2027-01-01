use glam::{IVec2, Vec2};
use rustc_hash::FxHashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Nothing,
    Open,
    Page([u16; 2]),
    Mixed(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Square {
    pub kind: Kind,
    pub low: f32,
    pub high: f32,
}

impl Square {
    pub const NOTHING: Self = Self::flat(Kind::Nothing);
    pub const OPEN: Self = Self::flat(Kind::Open);

    const fn flat(kind: Kind) -> Self {
        Self {
            kind,
            low: 0.0,
            high: 0.0,
        }
    }
}

pub(super) const QUARTERS: [IVec2; 4] = [IVec2::ZERO, IVec2::X, IVec2::Y, IVec2::ONE];

#[derive(Debug)]
pub(super) struct Tree {
    depth: u32,
    around: Square,
    roots: FxHashMap<IVec2, Square>,
    inner: Vec<Square>,
    free: Vec<u32>,
}

impl Tree {
    pub fn new(depth: u32, endless: bool) -> Self {
        Self {
            depth,
            around: if endless {
                Square::OPEN
            } else {
                Square::NOTHING
            },
            roots: FxHashMap::default(),
            inner: Vec::new(),
            free: Vec::new(),
        }
    }

    pub fn root(&self, at: IVec2) -> Square {
        self.roots.get(&at).copied().unwrap_or(self.around)
    }

    pub fn quarter(&self, square: Square, place: usize) -> Square {
        match square.kind {
            Kind::Mixed(first) => self.inner[first as usize + place],
            _ => square,
        }
    }

    pub fn block(&self, at: IVec2) -> Square {
        let mut square = self.root(at.div_euclid(IVec2::splat(1 << self.depth)));
        for step in (0..self.depth).rev() {
            square = self.quarter(square, place_of(at, step));
        }
        square
    }

    pub fn put(&mut self, at: IVec2, block: Option<Square>) {
        let root = at.div_euclid(IVec2::splat(1 << self.depth));
        let square = self.root(root);
        let square = self.with(square, at, self.depth, block.unwrap_or(self.around));
        self.roots.insert(root, square);
    }

    fn with(&mut self, square: Square, at: IVec2, depth: u32, block: Square) -> Square {
        let Some(depth) = depth.checked_sub(1) else {
            return block;
        };
        let first = match square.kind {
            Kind::Mixed(first) => first as usize,
            _ if square == block => return square,
            _ => {
                let first = self.free.pop().map_or(self.inner.len(), |at| at as usize);
                self.inner.resize(self.inner.len().max(first + 4), square);
                self.inner[first..first + 4].fill(square);
                first
            }
        };
        let place = first + place_of(at, depth);
        self.inner[place] = self.with(self.inner[place], at, depth, block);
        let four = &self.inner[first..first + 4];
        if matches!(four[0].kind, Kind::Nothing | Kind::Open)
            && four.iter().all(|square| *square == four[0])
        {
            self.free.push(first as u32);
            return four[0];
        }
        let wet = four.iter().filter(|square| square.kind != Kind::Nothing);
        let (low, high) = wet.fold((f32::MAX, f32::MIN), |(low, high), square| {
            (low.min(square.low), high.max(square.high))
        });
        Square {
            kind: Kind::Mixed(first as u32),
            low,
            high,
        }
    }
}

fn place_of(at: IVec2, depth: u32) -> usize {
    let bit = |at: i32| (at >> depth & 1) as usize;
    bit(at.x) | bit(at.y) << 1
}

pub(super) fn cut_by(
    planes: &[glam::Vec4; 6],
    left: u8,
    low: Vec2,
    side: f32,
    heights: (f32, f32),
) -> Option<u8> {
    let mut still = left;
    for (at, plane) in planes.iter().enumerate() {
        if left >> at & 1 == 0 {
            continue;
        }
        let from = plane.x * low.x + plane.z * low.y + plane.w;
        let (x, z) = (plane.x * side, plane.z * side);
        let (bottom, top) = (plane.y * heights.0, plane.y * heights.1);
        let farthest = from + x.max(0.0) + z.max(0.0) + bottom.max(top);
        let nearest = from + x.min(0.0) + z.min(0.0) + bottom.min(top);
        if farthest < 0.0 {
            return None;
        }
        if nearest >= 0.0 {
            still &= !(1 << at);
        }
    }
    Some(still)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(at: u16, low: f32, high: f32) -> Square {
        let kind = Kind::Page([at, 0]);
        Square { kind, low, high }
    }

    #[test]
    fn tree_tracks_block_insertion_and_removal() {
        for endless in [false, true] {
            let mut tree = Tree::new(3, endless);
            let around = tree.around;
            let blocks: Vec<(IVec2, Square)> = (0..60)
                .map(|at: i32| {
                    let place = IVec2::new(at * 7 % 23 - 11, at * 5 % 19 - 9);
                    (place, page(at as u16, at as f32 * -0.5, at as f32))
                })
                .collect();
            for (at, square) in &blocks {
                tree.put(*at, Some(*square));
            }
            for (at, square) in &blocks {
                assert_eq!(tree.block(*at), *square, "{at}");
            }
            assert_eq!(tree.block(IVec2::new(12, 12)), around);
            for (at, _) in &blocks {
                tree.put(*at, None);
            }
            for (at, _) in &blocks {
                assert_eq!(tree.block(*at), around, "{at}");
            }
            assert_eq!(tree.free.len() * 4, tree.inner.len());
        }
    }

    #[test]
    fn square_bounds_match_water_extrema() {
        let mut tree = Tree::new(2, false);
        tree.put(IVec2::new(0, 0), Some(page(0, 3.0, 4.0)));
        tree.put(IVec2::new(3, 3), Some(page(1, -7.0, 2.0)));
        let heights = |tree: &Tree| (tree.root(IVec2::ZERO).low, tree.root(IVec2::ZERO).high);
        assert_eq!(heights(&tree), (-7.0, 4.0));
        tree.put(IVec2::new(3, 3), None);
        assert_eq!(heights(&tree), (3.0, 4.0), "dry ground is no water at 0");
    }
}
