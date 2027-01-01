use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use glam::{IVec2, Vec3};

const SIDE: i32 = 8;

type Bounds = Option<(Vec3, Vec3)>;

struct Square<T> {
    tiles: [Option<Arc<T>>; (SIDE * SIDE) as usize],
    count: usize,
    bounds: OnceLock<Bounds>,
}

impl<T> Default for Square<T> {
    fn default() -> Self {
        Self {
            tiles: std::array::from_fn(|_| None),
            count: 0,
            bounds: OnceLock::new(),
        }
    }
}

impl<T> Clone for Square<T> {
    fn clone(&self) -> Self {
        Self {
            tiles: self.tiles.clone(),
            count: self.count,
            bounds: self.bounds.clone(),
        }
    }
}

fn split(x: i32, z: i32) -> ((i32, i32), usize) {
    let local = z.rem_euclid(SIDE) * SIDE + x.rem_euclid(SIDE);
    ((z.div_euclid(SIDE), x.div_euclid(SIDE)), local as usize)
}

pub(super) struct Sheet<T> {
    squares: BTreeMap<(i32, i32), Arc<Square<T>>>,
    count: usize,
}

impl<T> Default for Sheet<T> {
    fn default() -> Self {
        Self {
            squares: BTreeMap::new(),
            count: 0,
        }
    }
}

impl<T> Clone for Sheet<T> {
    fn clone(&self) -> Self {
        Self {
            squares: self.squares.clone(),
            count: self.count,
        }
    }
}

impl<T> Sheet<T> {
    pub(super) fn get(&self, x: i32, z: i32) -> Option<&Arc<T>> {
        let (square, local) = split(x, z);
        self.squares.get(&square)?.tiles[local].as_ref()
    }

    pub(super) fn put(&mut self, x: i32, z: i32, tile: Option<Arc<T>>) {
        let (at, local) = split(x, z);
        if tile.is_none() && !self.squares.contains_key(&at) {
            return;
        }
        let square = Arc::make_mut(self.squares.entry(at).or_default());
        square.bounds = OnceLock::new();
        let now = usize::from(tile.is_some());
        let was = usize::from(std::mem::replace(&mut square.tiles[local], tile).is_some());
        square.count = square.count + now - was;
        self.count = self.count + now - was;
        if square.count == 0 {
            self.squares.remove(&at);
        }
    }

    pub(super) fn len(&self) -> usize {
        self.count
    }

    pub(super) fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (i32, i32, &Arc<T>)> {
        let mut rows: Vec<i32> = self.squares.keys().map(|(z, _)| *z).collect();
        rows.dedup();
        rows.into_iter()
            .flat_map(|row| (0..SIDE).map(move |z| (row, z)))
            .flat_map(move |(row, z)| {
                self.squares
                    .range((row, i32::MIN)..=(row, i32::MAX))
                    .flat_map(move |((_, column), square)| {
                        let tiles = &square.tiles[(z * SIDE) as usize..][..SIDE as usize];
                        tiles.iter().enumerate().filter_map(move |(x, tile)| {
                            let (x, z) = (column * SIDE + x as i32, row * SIDE + z);
                            Some((x, z, tile.as_ref()?))
                        })
                    })
            })
    }

    pub(super) fn extent(&self) -> Option<(IVec2, IVec2)> {
        let squares = self.squares.iter().map(|((z, x), square)| {
            let tiles = square.tiles.iter().enumerate();
            let (low, high) = tiles
                .filter(|(_, tile)| tile.is_some())
                .map(|(local, _)| IVec2::new(local as i32 % SIDE, local as i32 / SIDE))
                .fold((IVec2::MAX, IVec2::MIN), |(low, high), at| {
                    (low.min(at), high.max(at))
                });
            let corner = IVec2::new(*x, *z) * SIDE;
            (corner + low, corner + high)
        });
        squares.reduce(|(min, max), (low, high)| (min.min(low), max.max(high)))
    }

    pub(super) fn bounds(&self, of: impl Fn(i32, i32, &T) -> Bounds) -> Bounds {
        let squares = self.squares.iter().filter_map(|((z, x), square)| {
            *square.bounds.get_or_init(|| {
                let tiles = square.tiles.iter().enumerate();
                let tiles = tiles.filter_map(|(local, tile)| {
                    let local = local as i32;
                    of(
                        x * SIDE + local % SIDE,
                        z * SIDE + local / SIDE,
                        tile.as_ref()?,
                    )
                });
                round(tiles)
            })
        });
        round(squares)
    }

    pub(super) fn look_again(&mut self, x: i32, z: i32) {
        if let Some(square) = self.squares.get_mut(&split(x, z).0)
            && square.bounds.get().is_some()
        {
            Arc::make_mut(square).bounds = OnceLock::new();
        }
    }

    pub(super) fn compare(
        &self,
        other: &Self,
        same: impl Fn(&Arc<T>, &Arc<T>) -> bool,
        mut differs: impl FnMut(i32, i32),
    ) {
        let mut look =
            |(z, x): (i32, i32), mine: Option<&Square<T>>, theirs: Option<&Square<T>>| {
                for local in 0..(SIDE * SIDE) as usize {
                    let tile = |square: Option<&'_ Square<T>>| square?.tiles[local].clone();
                    let alike = match (tile(mine), tile(theirs)) {
                        (None, None) => true,
                        (Some(a), Some(b)) => Arc::ptr_eq(&a, &b) || same(&a, &b),
                        _ => false,
                    };
                    if !alike {
                        let local = local as i32;
                        differs(x * SIDE + local % SIDE, z * SIDE + local / SIDE);
                    }
                }
            };
        for (at, mine) in &self.squares {
            match other.squares.get(at) {
                Some(theirs) if Arc::ptr_eq(mine, theirs) => {}
                theirs => look(*at, Some(mine), theirs.map(|square| &**square)),
            }
        }
        for (at, theirs) in &other.squares {
            if !self.squares.contains_key(at) {
                look(*at, None, Some(theirs));
            }
        }
    }
}

pub(super) fn round(boxes: impl Iterator<Item = (Vec3, Vec3)>) -> Bounds {
    boxes.reduce(|(min, max), (low, high)| (min.min(low), max.max(high)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(places: &[(i32, i32)]) -> Sheet<i32> {
        let mut sheet = Sheet::default();
        for (x, z) in places {
            sheet.put(*x, *z, Some(Arc::new(x * 100 + z)));
        }
        sheet
    }

    #[test]
    fn tiles_iterate_in_row_order() {
        let places = [(9, 0), (-1, 0), (3, -9), (0, 1), (20, 0), (2, 7)];
        let sheet = sheet(&places);
        let found: Vec<(i32, i32)> = sheet.iter().map(|(x, z, _)| (x, z)).collect();
        assert_eq!(found, [(3, -9), (-1, 0), (9, 0), (20, 0), (0, 1), (2, 7)]);
        assert_eq!(sheet.len(), 6);
    }

    #[test]
    fn empty_square_releases_storage() {
        let mut sheet = sheet(&[(0, 0), (1, 0)]);
        sheet.put(1, 0, None);
        sheet.put(1, 0, None);
        assert_eq!((sheet.len(), sheet.squares.len()), (1, 1));
        sheet.put(0, 0, None);
        assert!(sheet.is_empty() && sheet.squares.is_empty());
    }

    #[test]
    fn copies_share_unmodified_squares() {
        let old = sheet(&[(0, 0), (40, 0), (-40, 3)]);
        let mut new = old.clone();
        new.put(41, 0, Some(Arc::new(7)));
        new.put(-40, 3, None);
        let shared = |at: (i32, i32)| Arc::ptr_eq(&old.squares[&at], &new.squares[&at]);
        assert!(shared((0, 0)) && !shared((0, 5)));
        let mut found = Vec::new();
        old.compare(&new, |a, b| a == b, |x, z| found.push((x, z)));
        found.sort_unstable();
        assert_eq!(found, [(-40, 3), (41, 0)]);
    }

    #[test]
    fn bounds_follow_tiles() {
        let of = |x: i32, z: i32, tile: &i32| {
            let at = Vec3::new(x as f32, *tile as f32, z as f32);
            Some((at, at))
        };
        let mut sheet = sheet(&[(0, 0), (40, 0)]);
        assert_eq!(sheet.bounds(of).unwrap().1, Vec3::new(40.0, 4000.0, 0.0));
        sheet.put(40, 0, None);
        assert_eq!(sheet.bounds(of).unwrap().1, Vec3::ZERO);
        sheet.look_again(0, 0);
        let risen = sheet.bounds(|x, z, tile| of(x, z, &(tile + 5)));
        assert_eq!(risen.unwrap().1.y, 5.0);
    }
}
