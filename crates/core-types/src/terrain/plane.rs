use std::ops::{Index, IndexMut, Range};

use super::tiles::TILE_SAMPLES;

#[derive(Clone)]
pub enum Plane<T> {
    One(T),
    Each(Box<[T; TILE_SAMPLES]>),
}

impl<T: Copy + PartialEq> Plane<T> {
    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        (0..TILE_SAMPLES).map(|index| self[index])
    }

    pub fn put(&mut self, index: usize, value: T) {
        if self[index] != value {
            self[index] = value;
        }
    }

    pub(super) fn change(&mut self, run: Range<usize>, to: impl Fn(T) -> T) {
        if let Self::One(value) = *self {
            let next = to(value);
            if next == value || run.len() == TILE_SAMPLES {
                *self = Self::One(next);
                return;
            }
            *self = Self::Each(Box::new([value; TILE_SAMPLES]));
        }
        if let Self::Each(values) = self {
            for value in &mut values[run] {
                *value = to(*value);
            }
        }
    }

    pub(super) fn settle(&mut self) {
        if let Self::Each(values) = self
            && values.iter().all(|value| *value == values[0])
        {
            *self = Self::One(values[0]);
        }
    }

    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::One(_) => size_of::<T>(),
            Self::Each(values) => size_of_val(&**values),
        }
    }
}

impl<T: Copy + PartialEq> PartialEq for Plane<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::One(a), Self::One(b)) => a == b,
            (Self::Each(a), Self::Each(b)) => a == b,
            (Self::One(one), Self::Each(each)) | (Self::Each(each), Self::One(one)) => {
                each.iter().all(|value| value == one)
            }
        }
    }
}

impl<T> Index<usize> for Plane<T> {
    type Output = T;

    #[inline]
    fn index(&self, index: usize) -> &T {
        match self {
            Self::One(value) => value,
            Self::Each(values) => &values[index],
        }
    }
}

impl<T: Copy> IndexMut<usize> for Plane<T> {
    fn index_mut(&mut self, index: usize) -> &mut T {
        if let Self::One(value) = *self {
            *self = Self::Each(Box::new([value; TILE_SAMPLES]));
        }
        match self {
            Self::Each(values) => &mut values[index],
            Self::One(_) => unreachable!("it was just spread out"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_planes_share_storage() {
        let mut plane = Plane::One(3u8);
        plane.put(7, 3);
        assert_eq!(plane.bytes(), 1);
        plane.put(7, 4);
        plane.settle();
        assert_eq!((plane[6], plane[7], plane[8]), (3, 4, 3));
        assert_eq!(plane.bytes(), TILE_SAMPLES);
        assert!(plane != Plane::One(3));
        plane.put(7, 3);
        assert!(plane == Plane::One(3));
        plane.settle();
        assert_eq!(plane.bytes(), 1);
    }
}
