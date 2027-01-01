use std::ops::{Index, IndexMut};
use std::sync::Arc;

use super::InstanceNode;
use crate::instance::chunk::{self, Chunk, SHIFT};

pub(crate) const CHUNK: usize = chunk::SPAN;

pub(crate) type Slot = Option<Arc<InstanceNode>>;

fn empty_chunk() -> Arc<Chunk<Slot>> {
    Arc::new(Chunk::filled(None))
}

pub(crate) struct TableMark {
    len: usize,
    chunks: Vec<std::sync::Weak<Chunk<Slot>>>,
}

#[derive(Clone, Default)]
pub(crate) struct NodeTable {
    chunks: Vec<Arc<Chunk<Slot>>>,
    len: usize,
}

impl NodeTable {
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub(crate) fn get(&self, slot: usize) -> Option<&Slot> {
        (slot < self.len).then(|| self.chunks[slot >> SHIFT].get(slot))
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, slot: usize) -> Option<&mut Slot> {
        if slot >= self.len {
            return None;
        }
        Some(chunk::slot_mut(&mut self.chunks[slot >> SHIFT], slot))
    }

    pub(crate) fn last(&self) -> Option<&Slot> {
        self.len.checked_sub(1).and_then(|slot| self.get(slot))
    }

    pub(crate) fn push(&mut self, value: Slot) {
        if self.len == self.chunks.len() * CHUNK {
            self.chunks.push(empty_chunk());
        }
        self.len += 1;
        let slot = self.len - 1;
        self[slot] = value;
    }

    pub(crate) fn pop(&mut self) -> Option<Slot> {
        let slot = self.len.checked_sub(1)?;
        let value = self[slot].take();
        self.len = slot;
        if self.len <= (self.chunks.len() - 1) * CHUNK {
            self.chunks.pop();
        }
        Some(value)
    }

    pub(crate) fn resize(&mut self, len: usize) {
        while self.len > len {
            self.pop();
        }
        let chunks = len.div_ceil(CHUNK);
        while self.chunks.len() < chunks {
            self.chunks.push(empty_chunk());
        }
        self.len = len;
    }

    pub(crate) fn reserve(&mut self, additional: usize) {
        self.chunks.reserve((self.len + additional).div_ceil(CHUNK));
    }

    pub(crate) fn slices(&self) -> impl DoubleEndedIterator<Item = &[Slot]> {
        let len = self.len;
        self.chunks
            .iter()
            .enumerate()
            .flat_map(move |(index, chunk)| chunk.slices((len - index * CHUNK).min(CHUNK)))
    }

    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &Slot> {
        self.slices().flat_map(|slice| slice.iter())
    }

    pub(crate) fn par_slices(&self) -> impl rayon::iter::ParallelIterator<Item = &[Slot]> {
        use rayon::prelude::*;
        let len = self.len;
        self.chunks
            .par_iter()
            .enumerate()
            .flat_map_iter(move |(index, chunk)| chunk.slices((len - index * CHUNK).min(CHUNK)))
    }

    pub(crate) fn mark(&self) -> TableMark {
        TableMark {
            len: self.len,
            chunks: self.chunks.iter().map(Arc::downgrade).collect(),
        }
    }

    pub(crate) fn is(&self, mark: &TableMark) -> bool {
        self.len == mark.len
            && self.chunks.len() == mark.chunks.len()
            && self
                .chunks
                .iter()
                .zip(&mark.chunks)
                .all(|(mine, marked)| std::ptr::eq(Arc::as_ptr(mine), marked.as_ptr()))
    }

    pub(crate) fn shares_chunk(&self, other: &NodeTable, index: usize) -> bool {
        match (self.chunks.get(index), other.chunks.get(index)) {
            (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
            _ => false,
        }
    }
}

impl Index<usize> for NodeTable {
    type Output = Slot;

    #[inline]
    fn index(&self, slot: usize) -> &Slot {
        assert!(slot < self.len, "slot {slot} past {}", self.len);
        self.chunks[slot >> SHIFT].get(slot)
    }
}

impl IndexMut<usize> for NodeTable {
    #[inline]
    fn index_mut(&mut self, slot: usize) -> &mut Slot {
        assert!(slot < self.len, "slot {slot} past {}", self.len);
        chunk::slot_mut(&mut self.chunks[slot >> SHIFT], slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(count: usize) -> NodeTable {
        let mut arena = super::super::InstanceArena::new();
        let mut table = NodeTable::default();
        for _ in 0..count {
            let id = arena.allocate(
                crate::instance::ClassId::Folder,
                "n",
                crate::instance::InstanceComponent::None,
            );
            table.push(arena.node_handle(id));
        }
        table
    }

    #[test]
    fn grows_and_shrinks_across_chunks() {
        let mut table = table(CHUNK * 2 + 5);
        assert_eq!(table.len(), CHUNK * 2 + 5);
        assert_eq!(table[CHUNK + 1].as_ref().unwrap().id, CHUNK as u64 + 2);
        assert_eq!(table.iter().count(), CHUNK * 2 + 5);
        assert_eq!(
            table.iter().next_back().unwrap().as_ref().unwrap().id,
            CHUNK as u64 * 2 + 5
        );
        for _ in 0..6 {
            table.pop();
        }
        assert_eq!(table.len(), CHUNK * 2 - 1);
        assert_eq!(table.chunks.len(), 2);
        table.resize(3);
        assert_eq!((table.len(), table.chunks.len()), (3, 1));
        table.resize(CHUNK + 1);
        assert!(table[CHUNK].is_none(), "grown slots are empty");
        assert!(table.get(CHUNK + 1).is_none());
    }

    #[test]
    fn write_after_share_copies_one_chunk() {
        let mut table = table(CHUNK * 3);
        let shared = table.clone();
        table[CHUNK + 7] = None;
        assert!(table.shares_chunk(&shared, 0));
        assert!(!table.shares_chunk(&shared, 1));
        assert!(table.shares_chunk(&shared, 2));
        assert!(shared[CHUNK + 7].is_some(), "the copy keeps its slot");
    }
}
