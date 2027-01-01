use super::*;

impl InstanceArena {
    pub fn global_mutation_revision(&self) -> u64 {
        self.mutation_revision
    }

    pub fn authored_revision(&self) -> u64 {
        self.mutation_revision.wrapping_sub(self.motion_writes)
    }

    pub(super) fn log_part_membership(&mut self, id: InstanceId) {
        if self
            .node(id)
            .is_some_and(|node| matches!(node.component, InstanceComponent::Object(_)))
        {
            self.mutation_revision = self.mutation_revision.wrapping_add(1);
            let revision = self.mutation_revision;
            self.log_object_write_all(revision, id);
        }
    }

    pub(super) fn settle_part_membership(&mut self, id: InstanceId, in_world: bool) {
        if let Some(InstanceComponent::Object(object)) = self.node(id).map(|node| &node.component) {
            if object.in_world != in_world
                && let Some(InstanceComponent::Object(object)) =
                    self.node_mut(id).map(|node| &mut node.component)
            {
                object.in_world = in_world;
            }
            self.mutation_revision = self.mutation_revision.wrapping_add(1);
            let revision = self.mutation_revision;
            self.log_object_write_all(revision, id);
            if let Some(node) = self.node(id) {
                node.mutation_revision.set(revision);
            }
        }
    }

    pub(super) fn forget_part_writes(&mut self) {
        self.mutation_revision = self.mutation_revision.wrapping_add(1);
        self.builtin_log.forget(self.mutation_revision);
    }

    pub fn identity(&self) -> u64 {
        self.identity
    }

    pub fn class_revision(&self, class: ComponentClass) -> u64 {
        self.class_revision[class as usize]
    }

    pub fn class_topology_revision(&self, class: ComponentClass) -> u64 {
        self.class_topology_revision[class as usize]
    }

    pub fn scene_effect_revision(&self) -> u64 {
        self.scene_effect_revision
    }

    pub fn collision_revision(&self) -> u64 {
        self.collision_revision
    }

    pub fn animation_revision(&self) -> u64 {
        self.animation_revision
    }

    pub(super) fn note_animation_topology(&mut self, id: InstanceId) {
        if self
            .get(id)
            .is_some_and(|node| is_animation_data(&node.component))
        {
            self.animation_revision = self.animation_revision.wrapping_add(1);
        }
    }

    pub fn note_collision_changed(&mut self) {
        self.mutation_revision = self.mutation_revision.wrapping_add(1);
        self.collision_revision = self.mutation_revision;
    }

    pub fn mutation_mark(&self) -> u64 {
        self.mutation_revision
    }

    pub fn mutation_revision(&self, id: InstanceId) -> Option<u64> {
        self.get(id).map(|node| node.mutation_revision())
    }

    pub fn note_component_replaced(&mut self, id: InstanceId) {
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.gui_topology_revision = self.gui_topology_revision.wrapping_add(1);
        self.bump_all_class_topologies();
        self.mutation_revision = self.mutation_revision.wrapping_add(1);
        if self.is_object(id) {
            let revision = self.mutation_revision;
            self.log_object_write_all(revision, id);
        }
    }

    pub fn note_focus_request(&mut self, id: InstanceId, request: i8) {
        self.focus_requests.push((id, request));
    }

    pub fn take_focus_requests(&mut self) -> Vec<(InstanceId, i8)> {
        std::mem::take(&mut self.focus_requests)
    }

    pub fn topology_revision(&self) -> u64 {
        self.topology_revision
    }

    pub fn trace_gui_writes(&mut self, enabled: bool) {
        self.gui_write_trace = enabled.then(HashMap::new);
    }

    pub fn drain_gui_write_trace(&mut self) -> Vec<(InstanceId, u32)> {
        let Some(trace) = self.gui_write_trace.as_mut() else {
            return Vec::new();
        };
        let mut writers: Vec<(InstanceId, u32)> = trace.drain().collect();
        writers.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
        writers
    }

    pub fn journal_metadata(&mut self) {
        if self.metadata_journal.is_none() {
            self.metadata_journal = Some(Vec::new());
        }
    }

    pub fn take_metadata_changes(&mut self) -> Vec<InstanceId> {
        let Some(journal) = self.metadata_journal.as_mut() else {
            return Vec::new();
        };
        let mut ids = std::mem::take(journal);
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub fn journal_topology(&mut self) {
        if self.topology_journal.is_none() {
            self.topology_journal = Some(TopologyChanges::default());
        }
    }

    pub fn take_topology_changes(&mut self) -> TopologyChanges {
        let Some(journal) = self.topology_journal.as_mut() else {
            return TopologyChanges::default();
        };
        let mut changes = std::mem::take(journal);
        changes.moved.sort_unstable();
        changes.moved.dedup();
        changes
    }

    #[inline]
    pub(super) fn note_moved(&mut self, id: InstanceId) {
        if let Some(journal) = self.topology_journal.as_mut() {
            if journal.moved.len() >= TOPOLOGY_JOURNAL_LIMIT {
                journal.moved.clear();
                journal.overflowed = true;
            } else if !journal.overflowed {
                journal.moved.push(id);
            }
        }
    }

    #[inline]
    pub(super) fn note_metadata(&mut self, id: InstanceId) {
        if let Some(journal) = self.metadata_journal.as_mut() {
            journal.push(id);
        }
    }

    pub(in crate::instance) fn queue_event(&mut self, target: InstanceId, kind: InstanceEventKind) {
        self.events.push(InstanceEvent { target, kind });
    }

    pub fn notify_changed(
        &mut self,
        id: InstanceId,
        property: impl Into<std::borrow::Cow<'static, str>>,
    ) {
        if self.live(id).is_some() {
            self.events.push(InstanceEvent {
                target: id,
                kind: InstanceEventKind::Changed(property.into()),
            });
        }
    }

    pub fn drain_events(&mut self) -> Vec<InstanceEvent> {
        let reclaimable = std::mem::take(&mut self.reclaimable);
        for id in reclaimable {
            self.reclaim(id);
        }
        self.reclaimable = std::mem::take(&mut self.doomed);
        std::mem::take(&mut self.events)
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    pub fn changed_since(&self, from: usize, id: InstanceId, property: &str) -> bool {
        self.events[from.min(self.events.len())..]
            .iter()
            .any(|event| {
                event.target == id
                    && matches!(&event.kind, InstanceEventKind::Changed(name) if name == property)
            })
    }
}
