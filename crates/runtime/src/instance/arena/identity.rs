use super::*;

impl InstanceArena {
    pub fn next_id(&self) -> InstanceId {
        self.next_id
    }

    /// Ids below `next` are spoken for: nothing made here from now on gets
    /// one. For an arena reloaded under ids an earlier arena issued, which
    /// must not hand out an id that arena already gave away.
    pub fn reserve_ids(&mut self, next: InstanceId) {
        self.next_id = self.next_id.max(next);
    }

    pub fn use_client_ids(&mut self) {
        self.next_id = self.next_id.max(CLIENT_IDS);
    }

    pub(crate) fn issued_here(&self, id: InstanceId) -> bool {
        id < self.next_id && !(self.next_id >= CLIENT_IDS && id < CLIENT_IDS)
    }

    pub fn guid(&self, id: InstanceId) -> Option<&Guid> {
        self.get(id).map(|n| &n.guid)
    }

    pub fn unique_id(&self, id: InstanceId) -> Option<u64> {
        self.get(id).and_then(|node| node.unique_id)
    }

    pub fn ensure_unique_id(&mut self, id: InstanceId) -> Option<u64> {
        if let Some(unique_id) = self.live(id)?.unique_id {
            return Some(unique_id);
        }
        let mut unique_id = fresh_unique_id();
        while self.unique_ids.contains_key(&unique_id) {
            unique_id = fresh_unique_id();
        }
        self.node_mut(id)?.unique_id = Some(unique_id);
        self.unique_ids.insert(unique_id, id);
        Some(unique_id)
    }

    /// Replaces an instance's persistent identity. For a tool that is *moving* an
    /// instance by rebuilding it — a class change — and must not change who it is.
    pub fn set_unique_id(
        &mut self,
        id: InstanceId,
        unique_id: Option<u64>,
    ) -> Result<(), ArenaError> {
        if self.live(id).is_none() {
            return Err(ArenaError::Missing);
        }
        if let Some(previous) = self.node(id).and_then(|node| node.unique_id)
            && self.unique_ids.get(&previous) == Some(&id)
        {
            self.unique_ids.remove(&previous);
        }
        if let Some(unique_id) = unique_id
            && let Some(holder) = self.unique_ids.insert(unique_id, id)
            && holder != id
            && let Some(node) = self.node_mut(holder)
        {
            node.unique_id = None;
        }
        if let Some(node) = self.node_mut(id) {
            node.unique_id = unique_id;
        }
        Ok(())
    }

    pub fn find_by_unique_id(&self, unique_id: u64) -> Option<InstanceId> {
        let id = *self.unique_ids.get(&unique_id)?;
        self.live(id).map(|node| node.id)
    }
}
