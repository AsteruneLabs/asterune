use std::collections::HashMap;
use std::sync::Arc;

use super::BuildIdHasher;
use super::arena::CLIENT_IDS;

const LEAF_SHIFT: usize = 6;
const LEAF: usize = 1 << LEAF_SHIFT;
const LEAF_MASK: usize = LEAF - 1;
const FAN: usize = 64;
pub(crate) const SHIFT: usize = 12;
pub(crate) const SPAN: usize = LEAF * FAN;
pub(crate) const MASK: usize = SPAN - 1;

#[derive(Clone)]
pub(crate) struct Chunk<T> {
    leaves: [Arc<[T; LEAF]>; FAN],
}

impl<T: Clone> Chunk<T> {
    pub(crate) fn filled(value: T) -> Self {
        let leaf: Arc<[T; LEAF]> = Arc::new(std::array::from_fn(|_| value.clone()));
        Self {
            leaves: std::array::from_fn(|_| Arc::clone(&leaf)),
        }
    }

    #[inline]
    pub(crate) fn get(&self, index: usize) -> &T {
        &self.leaves[(index & MASK) >> LEAF_SHIFT][index & LEAF_MASK]
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, index: usize) -> &mut T {
        &mut Arc::make_mut(&mut self.leaves[(index & MASK) >> LEAF_SHIFT])[index & LEAF_MASK]
    }

    pub(crate) fn slices(&self, len: usize) -> impl DoubleEndedIterator<Item = &[T]> {
        self.leaves
            .iter()
            .enumerate()
            .take(len.div_ceil(LEAF))
            .map(move |(index, leaf)| &leaf[..(len - index * LEAF).min(LEAF)])
    }
}

#[inline]
pub(crate) fn slot_mut<T: Clone>(chunk: &mut Arc<Chunk<T>>, index: usize) -> &mut T {
    Arc::make_mut(chunk).get_mut(index)
}

#[derive(Clone)]
pub(crate) struct Stack<T> {
    blocks: Vec<Arc<Vec<T>>>,
    len: usize,
}

impl<T> Default for Stack<T> {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            len: 0,
        }
    }
}

impl<T: Clone> Stack<T> {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn push(&mut self, value: T) {
        match self.blocks.last_mut() {
            Some(block) if block.len() < SPAN => Arc::make_mut(block).push(value),
            _ => {
                let mut block = Vec::with_capacity(SPAN);
                block.push(value);
                self.blocks.push(Arc::new(block));
            }
        }
        self.len += 1;
    }

    pub(crate) fn pop(&mut self) -> Option<T> {
        let block = self.blocks.last_mut()?;
        let value = Arc::make_mut(block).pop();
        if block.is_empty() {
            self.blocks.pop();
        }
        self.len -= 1;
        value
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.blocks.iter().flat_map(|block| block.iter())
    }

    pub(crate) fn contains(&self, value: &T) -> bool
    where
        T: PartialEq,
    {
        self.iter().any(|held| held == value)
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        let kept: Vec<T> = self.iter().filter(|value| keep(value)).cloned().collect();
        *self = Self::default();
        self.extend(kept);
    }
}

impl<T: Clone> Extend<T> for Stack<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, values: I) {
        for value in values {
            self.push(value);
        }
    }
}

const SHARDS: usize = 256;

#[derive(Clone)]
pub(crate) struct IdMap<V> {
    shards: Vec<Arc<HashMap<u64, V, BuildIdHasher>>>,
}

impl<V> Default for IdMap<V> {
    fn default() -> Self {
        Self { shards: Vec::new() }
    }
}

#[inline]
fn shard_of(key: u64) -> usize {
    (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize
}

impl<V: Clone> IdMap<V> {
    #[inline]
    pub(crate) fn get(&self, key: &u64) -> Option<&V> {
        self.shards.get(shard_of(*key))?.get(key)
    }

    #[inline]
    pub(crate) fn contains_key(&self, key: &u64) -> bool {
        self.get(key).is_some()
    }

    pub(crate) fn insert(&mut self, key: u64, value: V) -> Option<V> {
        if self.shards.is_empty() {
            self.shards = (0..SHARDS).map(|_| Arc::default()).collect();
        }
        Arc::make_mut(&mut self.shards[shard_of(key)]).insert(key, value)
    }

    pub(crate) fn remove(&mut self, key: &u64) -> Option<V> {
        let shard = self.shards.get_mut(shard_of(*key))?;
        if !shard.contains_key(key) {
            return None;
        }
        Arc::make_mut(shard).remove(key)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&u64, &V)> {
        self.shards.iter().flat_map(|shard| shard.iter())
    }
}

const DENSE_IDS: u64 = 1 << 26;

#[derive(Clone, Default)]
pub(crate) struct SlotMap {
    dense: [Vec<Arc<Chunk<u32>>>; 2],
    sparse: IdMap<u32>,
}

impl SlotMap {
    #[inline]
    fn dense_index(id: u64) -> Option<(usize, usize)> {
        let range = id / CLIENT_IDS;
        let index = id % CLIENT_IDS;
        (range < 2 && index < DENSE_IDS).then_some((range as usize, index as usize))
    }

    #[inline]
    pub(crate) fn get(&self, id: u64) -> Option<u32> {
        match Self::dense_index(id) {
            Some((range, index)) => self.dense[range]
                .get(index >> SHIFT)?
                .get(index)
                .checked_sub(1),
            None => self.sparse.get(&id).copied(),
        }
    }

    pub(crate) fn insert(&mut self, id: u64, slot: u32) {
        let Some((range, index)) = Self::dense_index(id) else {
            self.sparse.insert(id, slot);
            return;
        };
        let chunks = &mut self.dense[range];
        if index >> SHIFT >= chunks.len() {
            let empty = Arc::new(Chunk::filled(0));
            chunks.resize((index >> SHIFT) + 1, empty);
        }
        *slot_mut(&mut chunks[index >> SHIFT], index) = slot + 1;
    }

    pub(crate) fn remove(&mut self, id: u64) {
        if self.get(id).is_none() {
            return;
        }
        match Self::dense_index(id) {
            Some((range, index)) => {
                *slot_mut(&mut self.dense[range][index >> SHIFT], index) = 0;
            }
            None => {
                self.sparse.remove(&id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_map_finds_dense_and_sparse_ids() {
        let ids = [1, CLIENT_IDS + 5, DENSE_IDS - 1, DENSE_IDS, 1 << 60];
        let mut map = SlotMap::default();
        for (slot, id) in ids.into_iter().enumerate() {
            map.insert(id, slot as u32);
        }
        let shared = map.clone();
        map.insert(ids[1], 70);
        map.remove(ids[2]);
        map.remove(ids[4]);
        map.remove(2);
        assert_eq!(
            ids.map(|id| map.get(id)),
            [Some(0), Some(70), None, Some(3), None]
        );
        assert_eq!(
            ids.map(|id| shared.get(id)),
            [0, 1, 2, 3, 4].map(Some),
            "the copy keeps its slots"
        );
        let absent = [0, 2, 5, DENSE_IDS + 1, CLIENT_IDS];
        assert_eq!(absent.map(|id| map.get(id)), [None; 5]);
    }

    #[test]
    fn id_map_write_after_share_copies_one_shard() {
        let mut map = IdMap::default();
        for key in 0..100_000u64 {
            map.insert(key, key as u32);
        }
        let shared = map.clone();
        assert_eq!(map.insert(7, 70), Some(7));
        assert_eq!(map.remove(&8), Some(8));
        assert_eq!(map.remove(&8), None);
        assert_eq!(
            (map.iter().count(), shared.iter().count()),
            (99_999, 100_000)
        );
        assert_eq!((map.get(&7), shared.get(&7)), (Some(&70), Some(&7)));
        assert!(shared.contains_key(&8) && !map.contains_key(&8));
        let copied = (0..SHARDS)
            .filter(|shard| !Arc::ptr_eq(&map.shards[*shard], &shared.shards[*shard]))
            .count();
        assert!(copied <= 2, "{copied} shards copied");
    }

    #[test]
    fn stack_pops_in_reverse_across_blocks() {
        let mut stack = Stack::default();
        stack.extend(0..SPAN as u32 * 2 + 3);
        assert_eq!(stack.len(), SPAN * 2 + 3);
        let shared = stack.clone();
        let popped: Vec<u32> = std::iter::from_fn(|| stack.pop()).collect();
        let expected: Vec<u32> = (0..SPAN as u32 * 2 + 3).rev().collect();
        assert_eq!(popped, expected);
        assert_eq!(stack.len(), 0);
        assert_eq!(shared.len(), SPAN * 2 + 3, "the copy keeps its values");
        assert_eq!(shared.iter().copied().max(), Some(SPAN as u32 * 2 + 2));
    }

    #[test]
    fn stack_retain_keeps_order() {
        let mut stack = Stack::default();
        stack.extend(0..SPAN as u32 + 10);
        stack.retain(|value| value % 2 == 0);
        assert_eq!(stack.len(), SPAN / 2 + 5);
        assert!(!stack.contains(&3));
        stack.push(99_999);
        assert_eq!(stack.pop(), Some(99_999));
        assert_eq!(stack.pop(), Some(SPAN as u32 + 8));
    }

    #[test]
    fn write_after_share_copies_one_leaf() {
        let mut chunk = Arc::new(Chunk::filled(Arc::new(0u32)));
        for index in 0..SPAN {
            *slot_mut(&mut chunk, index) = Arc::new(index as u32);
        }
        let shared = Arc::clone(&chunk);
        *slot_mut(&mut chunk, LEAF + 3) = Arc::new(7);
        assert!(!Arc::ptr_eq(&chunk, &shared));
        assert_eq!(
            **shared.get(LEAF + 3),
            (LEAF + 3) as u32,
            "the copy keeps its slot"
        );
        assert_eq!(**chunk.get(LEAF + 3), 7);
        for leaf in 0..FAN {
            let same = Arc::ptr_eq(&chunk.leaves[leaf], &shared.leaves[leaf]);
            assert_eq!(same, leaf != 1, "leaf {leaf}");
        }
        assert!(Arc::ptr_eq(chunk.get(LEAF + 4), shared.get(LEAF + 4)));
    }

    #[test]
    fn slices_cover_first_len_slots() {
        let chunk = Chunk::filled(1u8);
        let lengths: Vec<usize> = chunk.slices(LEAF * 2 + 5).map(<[u8]>::len).collect();
        assert_eq!(lengths, vec![LEAF, LEAF, 5]);
        assert_eq!(chunk.slices(0).count(), 0);
        assert_eq!(chunk.slices(SPAN).count(), FAN);
    }
}
