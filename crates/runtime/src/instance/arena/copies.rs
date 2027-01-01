use super::*;

#[derive(Clone, Copy)]
enum Identity<'a> {
    Fresh,
    Kept,
    Given(&'a dyn Fn(InstanceId) -> u64),
}

struct Graft<'a> {
    identity: Identity<'a>,
    mapping: HashMap<InstanceId, InstanceId>,
    referenced: HashSet<InstanceId>,
    holders: Vec<InstanceId>,
    made: Vec<InstanceId>,
}

impl InstanceArena {
    pub fn destroy(&mut self, id: InstanceId) -> Result<(), ArenaError> {
        if self.live(id).is_none() {
            return Err(ArenaError::Missing);
        }
        self.reparent(id, None, true)?;
        let mut all = self.descendants(id);
        all.push(id);
        for &target in all.iter().rev() {
            self.note_moved(target);
            for tag in self
                .node(target)
                .map(|node| node.tags.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
            {
                self.events.push(InstanceEvent {
                    target,
                    kind: InstanceEventKind::TagRemoved(tag),
                });
            }
            self.unindex_all_tags(target);
            if !self.components.is_empty()
                && let Some(slot) = self.slot_of(target)
            {
                for key in self.components.note_destroyed(slot as u32, target) {
                    self.events.push(InstanceEvent {
                        target,
                        kind: InstanceEventKind::ComponentRemoved(key),
                    });
                }
            }
            let indexed = self.node(target).map(Indexed::of);
            if let Some(node) = self.node_mut(target) {
                node.destroyed = true;
                let unique_id = node.unique_id;
                self.destroyed_count += 1;
                if let Some(unique_id) = unique_id
                    && self.unique_ids.get(&unique_id) == Some(&target)
                {
                    self.unique_ids.remove(&unique_id);
                }
            }
            if let Some(indexed) = indexed {
                self.note_node_destroyed(target, indexed);
            }
            self.log_part_membership(target);
            self.doomed.push(target);
            self.events.push(InstanceEvent {
                target,
                kind: InstanceEventKind::Destroyed,
            });
        }
        self.topology_revision = self.topology_revision.wrapping_add(1);
        if !self.components.is_empty() {
            self.apply_destroy_policies(&all);
        }
        Ok(())
    }

    pub(super) fn reclaim(&mut self, id: InstanceId) {
        let Some(slot) = self.slot_of(id) else {
            return;
        };
        if !self.nodes[slot].as_ref().is_some_and(|node| node.destroyed) {
            return;
        }
        if !self.components.is_empty() {
            self.components.free_slot(slot as u32);
        }
        self.nodes[slot] = None;
        self.vacant.push(slot as u32);
        self.slots.remove(id);
        self.destroyed_count -= 1;
    }

    pub fn clone_subtree(&mut self, id: InstanceId) -> Result<InstanceId, ArenaError> {
        if !self.get(id).ok_or(ArenaError::Missing)?.archivable {
            return Err(ArenaError::NotArchivable);
        }
        let checkpoint = self.checkpoint();
        let mut seen = HashSet::new();
        let mut mapping = HashMap::new();
        let root = match self.clone_inner(id, None, &mut seen, &mut mapping) {
            Ok(root) => root,
            Err(error) => {
                self.roll_back(checkpoint);
                return Err(error);
            }
        };
        self.remap_refs(root, |reference| {
            Some(*mapping.get(&reference).unwrap_or(&reference))
        });
        Ok(root)
    }

    pub(super) fn remap_refs(
        &mut self,
        root: InstanceId,
        map: impl FnMut(InstanceId) -> Option<InstanceId>,
    ) {
        let mut subtree = vec![root];
        subtree.extend(self.descendants(root));
        self.remap_refs_of(&subtree, map);
    }

    fn remap_refs_of(
        &mut self,
        nodes: &[InstanceId],
        mut map: impl FnMut(InstanceId) -> Option<InstanceId>,
    ) {
        for &id in nodes {
            let Some(node) = self.node_mut(id) else {
                continue;
            };
            refs::remap_instance_refs(&mut node.component, &mut map);
            reflection::remap_variant_refs(&mut node.attributes, &mut map);
            if !self.components.is_empty()
                && let Some(slot) = self.slot_of(id)
            {
                self.components.remap_refs_at(slot as u32, &mut map);
            }
        }
    }

    pub fn clone_instance(&mut self, id: InstanceId) -> Result<InstanceId, ArenaError> {
        self.clone_subtree(id)
    }

    pub fn checkpoint(&self) -> ArenaCheckpoint {
        ArenaCheckpoint {
            next_id: self.next_id,
            events: self.events.len(),
            focus_requests: self.focus_requests.len(),
        }
    }

    pub fn roll_back(&mut self, checkpoint: ArenaCheckpoint) {
        if let Some(journal) = self.topology_journal.as_mut() {
            journal.moved.clear();
            journal.overflowed = true;
        }
        for id in checkpoint.next_id..self.next_id {
            let Some(slot) = self.slot_of(id) else {
                continue;
            };
            self.unindex_all_tags(id);
            if !self.components.is_empty() {
                self.components.free_slot(slot as u32);
            }
            let Some(node) = self.nodes[slot].take() else {
                continue;
            };
            if let Some(unique_id) = node.unique_id
                && self.unique_ids.get(&unique_id) == Some(&id)
            {
                self.unique_ids.remove(&unique_id);
            }
            if let Some(parent) = node.parent.filter(|parent| *parent < checkpoint.next_id)
                && let Some(parent) = self.node_mut(parent)
            {
                parent.children.retain(|child| *child != id);
            }
            if node.destroyed {
                self.destroyed_count -= 1;
                self.doomed.retain(|doomed| *doomed != id);
                self.reclaimable.retain(|doomed| *doomed != id);
            }
            self.vacant.push(slot as u32);
            self.slots.remove(id);
        }
        while self.nodes.last().is_some_and(|slot| slot.is_none()) {
            let slot = (self.nodes.len() - 1) as u32;
            self.nodes.pop();
            self.vacant.retain(|vacant| *vacant != slot);
        }
        if !self.components.is_empty() {
            self.components
                .forget_removals(checkpoint.next_id..self.next_id);
        }
        self.next_id = checkpoint.next_id;
        self.events.truncate(checkpoint.events);
        self.focus_requests.truncate(checkpoint.focus_requests);
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.gui_topology_revision = self.gui_topology_revision.wrapping_add(1);
        self.bump_all_class_topologies();
        self.forget_part_writes();
        self.animation_revision = self.animation_revision.wrapping_add(1);
    }

    pub fn graft_subtree(
        &mut self,
        source: &InstanceArena,
        root: InstanceId,
        parent: InstanceId,
    ) -> Result<InstanceId, ArenaError> {
        self.graft_subtree_with(source, root, parent, false, ExternalRefs::Clear)
    }

    pub fn graft_subtree_keeping_identity(
        &mut self,
        source: &InstanceArena,
        root: InstanceId,
        parent: InstanceId,
    ) -> Result<InstanceId, ArenaError> {
        self.graft_subtree_with(source, root, parent, true, ExternalRefs::Resolve)
    }

    pub fn graft_node_keeping_identity(
        &mut self,
        source: &InstanceArena,
        root: InstanceId,
        parent: InstanceId,
    ) -> Result<InstanceId, ArenaError> {
        self.graft(source, root, parent, true, ExternalRefs::Resolve, false)
    }

    pub fn take_node_from(
        &mut self,
        id: InstanceId,
        source: &InstanceArena,
        from: InstanceId,
    ) -> Result<(), ArenaError> {
        let (class, parent) = {
            let node = self.live(id).ok_or(ArenaError::Missing)?;
            (node.class, node.parent)
        };
        let taken_from = source.get(from).ok_or(ArenaError::Missing)?;
        if taken_from.class != class {
            return Err(ArenaError::InvalidParent);
        }
        let editor_locked = taken_from.editor_locked;
        let host = parent
            .filter(|parent| self.live(*parent).is_some())
            .unwrap_or(id);
        let temporary = self.graft(source, from, host, false, ExternalRefs::Resolve, false)?;
        let taken = self.get(temporary).ok_or(ArenaError::Missing)?.clone();
        let result = (|| {
            self.replace_components(id, temporary)
                .map_err(|_| ArenaError::Missing)?;
            let old_tags = self.get(id).ok_or(ArenaError::Missing)?.tags.clone();
            for tag in old_tags.difference(&taken.tags) {
                self.remove_tag(id, tag)?;
            }
            for tag in taken.tags.difference(&old_tags) {
                self.add_tag(id, tag)?;
            }
            self.set_name(id, taken.name.clone())?;
            {
                let node = self.get_mut(id).ok_or(ArenaError::Missing)?;
                node.component = taken.component.clone();
                node.attributes = taken.attributes.clone();
                node.archivable = taken.archivable;
                node.scene = taken.scene.clone();
                node.editor_locked = editor_locked;
            }
            self.note_component_replaced(id);
            if let Some(node) = self.get_mut(id) {
                refs::visit_instance_refs(&mut node.component, |reference| {
                    if *reference == temporary {
                        *reference = id;
                    }
                });
                reflection::remap_variant_refs(&mut node.attributes, &mut |reference| {
                    Some(if reference == temporary {
                        id
                    } else {
                        reference
                    })
                });
            }
            Ok(())
        })();
        let _ = self.destroy(temporary);
        result
    }

    pub fn graft_subtree_with(
        &mut self,
        source: &InstanceArena,
        root: InstanceId,
        parent: InstanceId,
        keep_identity: bool,
        external: ExternalRefs,
    ) -> Result<InstanceId, ArenaError> {
        self.graft(source, root, parent, keep_identity, external, true)
    }

    pub fn graft_with_ids(
        &mut self,
        source: &InstanceArena,
        root: InstanceId,
        parent: InstanceId,
        ids: &dyn Fn(InstanceId) -> u64,
    ) -> Result<InstanceId, ArenaError> {
        self.graft_as(
            source,
            root,
            parent,
            Identity::Given(ids),
            ExternalRefs::Clear,
            true,
        )
    }

    fn graft(
        &mut self,
        source: &InstanceArena,
        root: InstanceId,
        parent: InstanceId,
        keep_identity: bool,
        external: ExternalRefs,
        children: bool,
    ) -> Result<InstanceId, ArenaError> {
        let identity = if keep_identity {
            Identity::Kept
        } else {
            Identity::Fresh
        };
        self.graft_as(source, root, parent, identity, external, children)
    }

    fn graft_as(
        &mut self,
        source: &InstanceArena,
        root: InstanceId,
        parent: InstanceId,
        identity: Identity<'_>,
        external: ExternalRefs,
        children: bool,
    ) -> Result<InstanceId, ArenaError> {
        if source.get(root).is_none() {
            return Err(ArenaError::Missing);
        }
        if self.live(parent).is_none() {
            return Err(ArenaError::ParentDestroyed);
        }
        let checkpoint = self.checkpoint();
        let mut graft = Graft {
            identity,
            mapping: HashMap::new(),
            referenced: HashSet::new(),
            holders: Vec::new(),
            made: Vec::new(),
        };
        let grafted = match self
            .graft_inner(source, root, None, &mut graft, children)
            .and_then(|grafted| {
                self.attach_built(grafted, parent, std::mem::take(&mut graft.made).into())?;
                Ok(grafted)
            }) {
            Ok(grafted) => grafted,
            Err(error) => {
                self.roll_back(checkpoint);
                return Err(error);
            }
        };
        if graft.referenced.is_empty() {
            return Ok(grafted);
        }
        let resolved: HashMap<InstanceId, Option<InstanceId>> = graft
            .referenced
            .iter()
            .filter(|reference| !graft.mapping.contains_key(reference))
            .map(|reference| {
                let target = match external {
                    ExternalRefs::Clear => None,
                    ExternalRefs::Resolve => source
                        .unique_id(*reference)
                        .and_then(|identity| self.find_by_unique_id(identity)),
                };
                (*reference, target)
            })
            .collect();
        let mapping = &graft.mapping;
        self.remap_refs_of(&graft.holders, |reference| match mapping.get(&reference) {
            Some(copy) => Some(*copy),
            None => resolved.get(&reference).copied().flatten(),
        });
        Ok(grafted)
    }

    fn graft_inner(
        &mut self,
        source: &InstanceArena,
        source_id: InstanceId,
        parent: Option<InstanceId>,
        graft: &mut Graft<'_>,
        children: bool,
    ) -> Result<InstanceId, ArenaError> {
        let mut node = source.get(source_id).ok_or(ArenaError::Missing)?.clone();
        if !children {
            node.children.clear();
        }
        let mut holds = false;
        refs::remap_instance_refs(&mut node.component, |reference| {
            graft.referenced.insert(reference);
            holds = true;
            Some(reference)
        });
        reflection::remap_variant_refs(&mut node.attributes, &mut |reference| {
            graft.referenced.insert(reference);
            holds = true;
            Some(reference)
        });
        let id = self.allocate(node.class, node.name, node.component);
        graft.mapping.insert(source_id, id);
        graft.made.push(id);
        let grafted = self.get_mut(id).expect("just allocated");
        grafted.archivable = node.archivable;
        grafted.attributes = node.attributes;
        grafted.scene = node.scene;
        match graft.identity {
            Identity::Fresh => {
                if let Some(link) = grafted.scene.as_mut() {
                    link.beside = false;
                }
            }
            Identity::Kept => {
                if let Some(identity) = node.unique_id
                    && self.find_by_unique_id(identity).is_none()
                {
                    self.set_unique_id(id, Some(identity))?;
                }
            }
            Identity::Given(ids) => self.set_unique_id(id, Some(ids(source_id)))?,
        }
        for tag in &node.tags {
            self.add_tag(id, tag)?;
        }
        self.graft_components(source, source_id, id);
        if !source.components.is_empty()
            && let Some(slot) = source.slot_of(source_id)
        {
            let targets = source.components.targets_at(slot as u32);
            if !targets.is_empty() {
                holds = true;
                graft.referenced.extend(targets);
            }
        }
        if holds {
            graft.holders.push(id);
        }
        match parent {
            Some(parent) => self.link_fresh_child(id, parent),
            None => {
                if let Some(world) = source.world_pose(source_id) {
                    self.set_world_frame(id, world);
                }
            }
        }
        for child in node.children {
            self.graft_inner(source, child, Some(id), graft, true)?;
        }
        Ok(id)
    }

    pub(super) fn clone_inner(
        &mut self,
        id: InstanceId,
        parent: Option<InstanceId>,
        seen: &mut HashSet<InstanceId>,
        mapping: &mut HashMap<InstanceId, InstanceId>,
    ) -> Result<InstanceId, ArenaError> {
        if !seen.insert(id) {
            return Err(ArenaError::Cycle);
        }
        let source = self.get(id).ok_or(ArenaError::Missing)?.clone();
        let clone = self.allocate(source.class, source.name, source.component);
        mapping.insert(id, clone);
        let clone_node = self.get_mut(clone).unwrap();
        clone_node.archivable = source.archivable;
        clone_node.attributes = source.attributes.clone();
        clone_node.scene = source.scene.clone();
        if let Some(link) = clone_node.scene.as_mut() {
            link.beside = false;
        }
        let source_tags = source.tags.clone();
        match &mut clone_node.component {
            InstanceComponent::Object(object) => {
                object.in_world = false;
            }
            InstanceComponent::GuiObject(gui) => {
                if let Some(video) = gui.video.as_deref_mut() {
                    video.autoplayed = false;
                }
            }
            _ => {}
        }
        for tag in &source_tags {
            self.add_tag(clone, tag)?;
        }
        self.copy_components(id, clone);
        match parent {
            Some(parent) => self.set_parent_keeping_local(clone, Some(parent))?,
            None => {
                if let Some(world) = self.world_pose(id) {
                    self.set_world_frame(clone, world);
                }
            }
        }
        for child in source.children {
            if self.get(child).is_some_and(|n| n.archivable) {
                self.clone_inner(child, Some(clone), seen, mapping)?;
            }
        }
        Ok(clone)
    }
}
