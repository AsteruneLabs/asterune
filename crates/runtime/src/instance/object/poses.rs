use std::collections::HashSet;
use std::sync::Arc;

use super::Pose;
use crate::instance::{BuildIdHasher, InstanceId};

use crate::instance::chunk::{self, Chunk, SHIFT, SPAN as CHUNK};

const JOURNAL_LIMIT: usize = 1 << 17;

fn empty_chunk() -> Arc<Chunk<Pose>> {
    Arc::new(Chunk::filled(Pose::IDENTITY))
}

#[derive(Clone, Default)]
pub struct PoseTable {
    chunks: Vec<Arc<Chunk<Pose>>>,
    pub(crate) dirty: Vec<InstanceId>,
    pub(crate) dirty_set: HashSet<InstanceId, BuildIdHasher>,
    journal: Vec<(u64, InstanceId)>,
    floor: u64,
    revision: u64,
}

impl PoseTable {
    pub fn share(&self) -> Self {
        Self {
            chunks: self.chunks.clone(),
            dirty: self.dirty.clone(),
            dirty_set: self.dirty_set.clone(),
            journal: Vec::new(),
            floor: self.revision,
            revision: self.revision,
        }
    }

    #[inline]
    pub(crate) fn get(&self, slot: usize) -> Pose {
        self.chunks
            .get(slot >> SHIFT)
            .map_or(Pose::IDENTITY, |chunk| *chunk.get(slot))
    }

    #[inline]
    pub(crate) fn set(&mut self, slot: usize, pose: Pose) -> bool {
        let chunk = slot >> SHIFT;
        while self.chunks.len() <= chunk {
            self.chunks.push(empty_chunk());
        }
        if *self.chunks[chunk].get(slot) == pose {
            return false;
        }
        *chunk::slot_mut(&mut self.chunks[chunk], slot) = pose;
        true
    }

    #[inline]
    pub(crate) fn is_clean(&self) -> bool {
        self.dirty.is_empty()
    }

    pub(crate) fn mark(&mut self, id: InstanceId) {
        if self.dirty_set.insert(id) {
            self.dirty.push(id);
        }
    }

    pub(crate) fn take_dirty_buffers(
        &mut self,
    ) -> (Vec<InstanceId>, HashSet<InstanceId, BuildIdHasher>) {
        (
            std::mem::take(&mut self.dirty),
            std::mem::take(&mut self.dirty_set),
        )
    }

    pub(crate) fn restore_dirty_buffers(
        &mut self,
        mut dirty: Vec<InstanceId>,
        mut dirty_set: HashSet<InstanceId, BuildIdHasher>,
    ) {
        if dirty.capacity() <= 4096 {
            dirty.clear();
            self.dirty = dirty;
        }
        if dirty_set.capacity() <= 4096 {
            dirty_set.clear();
            self.dirty_set = dirty_set;
        }
    }

    pub(crate) fn note_changed(&mut self, id: InstanceId) {
        self.revision += 1;
        if self.journal.len() >= JOURNAL_LIMIT {
            let keep = JOURNAL_LIMIT / 2;
            let cut = self.journal.len() - keep;
            self.floor = self.journal[cut - 1].0;
            self.journal.drain(..cut);
        }
        self.journal.push((self.revision, id));
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn changed_since(&self, revision: u64) -> Option<impl Iterator<Item = InstanceId> + '_> {
        if revision < self.floor {
            return None;
        }
        let start = self.journal.partition_point(|(at, _)| *at <= revision);
        Some(self.journal[start..].iter().map(|(_, id)| *id))
    }

    pub fn heap_bytes(&self) -> usize {
        self.chunks.len() * std::mem::size_of::<[Pose; CHUNK]>()
            + self.journal.capacity() * std::mem::size_of::<(u64, InstanceId)>()
    }
}
