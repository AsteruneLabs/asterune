use super::*;

impl InstanceArena {
    pub fn is_descendant_of(&self, id: InstanceId, ancestor: InstanceId) -> bool {
        let mut cursor = self.get(id).and_then(|n| n.parent);
        while let Some(current) = cursor {
            if current == ancestor {
                return true;
            }
            cursor = self.get(current).and_then(|n| n.parent);
        }
        false
    }

    pub fn set_parent(
        &mut self,
        id: InstanceId,
        parent: Option<InstanceId>,
    ) -> Result<(), ArenaError> {
        self.reparent(id, parent, false)
    }

    pub(crate) fn set_parent_keeping_local(
        &mut self,
        id: InstanceId,
        parent: Option<InstanceId>,
    ) -> Result<(), ArenaError> {
        self.reparent_with(id, parent, false, false)
    }

    pub(crate) fn attach_loaded(
        &mut self,
        links: &[(InstanceId, InstanceId)],
    ) -> Result<(), (InstanceId, InstanceId)> {
        for &(child, parent) in links {
            if self.live(child).is_none() || self.live(parent).is_none() || child == parent {
                return Err((child, parent));
            }
            if let Some(node) = self.node_mut(child) {
                node.parent = Some(parent);
            }
            if let Some(node) = self.node_mut(parent) {
                node.children.push(child);
            }
        }
        let mut stack: Vec<(InstanceId, bool)> = self
            .iter()
            .filter(|node| node.parent.is_none())
            .map(|node| (node.id, node.class == ClassId::World))
            .collect();
        let mut seen = vec![false; self.nodes.len()];
        let mut objects: Vec<(InstanceId, bool)> = Vec::new();
        while let Some((id, in_world)) = stack.pop() {
            if let Some(flag) = self.slot_of(id).and_then(|slot| seen.get_mut(slot)) {
                *flag = true;
            }
            let Some(node) = self.node(id) else { continue };
            if matches!(node.component, InstanceComponent::Object(_)) {
                objects.push((id, in_world));
            }
            for child in &node.children {
                let in_world = in_world
                    || self
                        .node(*child)
                        .is_some_and(|child| child.class == ClassId::World);
                stack.push((*child, in_world));
            }
        }
        if let Some(&(child, parent)) = links.iter().find(|(child, _)| {
            !self
                .slot_of(*child)
                .and_then(|slot| seen.get(slot).copied())
                .unwrap_or(false)
        }) {
            return Err((child, parent));
        }
        for (id, in_world) in objects {
            if let Some(InstanceComponent::Object(object)) =
                self.node(id).map(|node| &node.component)
                && object.in_world != in_world
                && let Some(InstanceComponent::Object(object)) =
                    self.node_mut(id).map(|node| &mut node.component)
            {
                object.in_world = in_world;
            }
        }
        let roots: Vec<InstanceId> = self
            .iter()
            .filter(|node| node.parent.is_none())
            .map(|node| node.id)
            .collect();
        for root in roots {
            self.mark_pose(root);
        }
        let mut convert = std::mem::take(&mut self.frames_to_convert);
        convert.sort_by_cached_key(|id| self.ancestors(Some(*id)).len());
        for id in convert {
            let Some(object) = self.object(id) else {
                continue;
            };
            let parent = self.parent_world(id);
            let frame = if object.world_authoritative() {
                parent.mul(object.frame)
            } else {
                parent.relative(object.frame)
            };
            if let Some(InstanceComponent::Object(object)) =
                self.node_mut(id).map(|node| &mut node.component)
            {
                object.frame = frame;
            }
        }
        self.flush_poses();
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.gui_topology_revision = self.gui_topology_revision.wrapping_add(1);
        self.bump_all_class_topologies();
        self.animation_revision = self.animation_revision.wrapping_add(1);
        self.mutation_revision = self.mutation_revision.wrapping_add(1);
        Ok(())
    }

    pub fn set_parent_locked(&mut self, id: InstanceId, locked: bool) -> Result<(), ArenaError> {
        self.get_mut(id).ok_or(ArenaError::Missing)?.parent_locked = locked;
        Ok(())
    }

    pub fn set_editor_locked(&mut self, id: InstanceId, locked: bool) -> Result<(), ArenaError> {
        self.get_mut(id).ok_or(ArenaError::Missing)?.editor_locked = locked;
        Ok(())
    }

    pub fn set_origin(&mut self, id: InstanceId, origin: InstanceOrigin) -> Result<(), ArenaError> {
        self.get_mut(id).ok_or(ArenaError::Missing)?.origin = origin;
        Ok(())
    }

    pub fn origin(&self, id: InstanceId) -> InstanceOrigin {
        self.get(id)
            .map_or(InstanceOrigin::Authored, |node| node.origin)
    }

    pub(super) fn reparent(
        &mut self,
        id: InstanceId,
        parent: Option<InstanceId>,
        force: bool,
    ) -> Result<(), ArenaError> {
        self.reparent_with(id, parent, force, true)
    }

    fn reparent_with(
        &mut self,
        id: InstanceId,
        parent: Option<InstanceId>,
        force: bool,
        keep_world: bool,
    ) -> Result<(), ArenaError> {
        self.reparent_moving(id, parent, force, keep_world, None)
    }

    pub(super) fn attach_built(
        &mut self,
        id: InstanceId,
        parent: InstanceId,
        moved: Arc<[InstanceId]>,
    ) -> Result<(), ArenaError> {
        self.reparent_moving(id, Some(parent), false, true, Some(moved))
    }

    pub(super) fn link_fresh_child(&mut self, id: InstanceId, parent: InstanceId) {
        self.note_gui_move(&[id], None, Some(parent));
        if let Some(node) = self.node_mut(id) {
            node.parent = Some(parent);
        }
        if let Some(node) = self.node_mut(parent) {
            node.children.push(id);
        }
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.mutation_revision = self.mutation_revision.wrapping_add(1);
        self.note_moved(id);
        self.note_animation_topology(id);
        self.settle_moved_frame(id, None);
    }

    fn reparent_moving(
        &mut self,
        id: InstanceId,
        parent: Option<InstanceId>,
        force: bool,
        keep_world: bool,
        moved: Option<Arc<[InstanceId]>>,
    ) -> Result<(), ArenaError> {
        let node = self.live(id).ok_or(ArenaError::Missing)?;
        if !phase::allow_datamodel_write(node.class.name()) {
            return Err(ArenaError::Missing);
        }
        let old_parent = node.parent;
        if old_parent == parent {
            return Ok(());
        }
        if node.parent_locked && !force {
            return Err(ArenaError::ParentLocked);
        }
        if parent == Some(id) || parent.is_some_and(|p| self.is_descendant_of(p, id)) {
            return Err(ArenaError::Cycle);
        }
        if parent.is_some_and(|p| self.live(p).is_none()) {
            return Err(ArenaError::ParentDestroyed);
        }
        let moved: Arc<[InstanceId]> = match moved {
            Some(moved) => moved,
            None => std::iter::once(id)
                .chain(self.walk_descendants(id))
                .collect(),
        };
        let kept_local = if keep_world {
            self.keep_world_across_move(id, parent)
        } else {
            None
        };
        let old_ancestors = self.ancestors(old_parent);
        let new_ancestors = self.ancestors(parent);
        for target in old_ancestors {
            self.events.push(InstanceEvent {
                target,
                kind: InstanceEventKind::DescendantsRemoving(Arc::clone(&moved)),
            });
        }
        if let Some(old) = old_parent {
            let children = &mut self.node_mut(old).unwrap().children;
            if let Some(index) = children.iter().rposition(|child| *child == id) {
                children.remove(index);
            }
            self.events.push(InstanceEvent {
                target: old,
                kind: InstanceEventKind::ChildRemoved(id),
            });
        }
        self.note_gui_move(&moved, old_parent, parent);
        self.node_mut(id).unwrap().parent = parent;
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.mutation_revision = self.mutation_revision.wrapping_add(1);
        let in_world = self.is_in_world(parent);
        for moved in moved.iter() {
            self.settle_part_membership(*moved, in_world);
            if self
                .node(*moved)
                .is_some_and(|node| is_scene_effect(&node.component))
            {
                self.scene_effect_revision = self.scene_effect_revision.wrapping_add(1);
            }
        }
        self.note_moved(id);
        self.note_animation_topology(id);
        self.settle_moved_frame(id, kept_local);
        if let Some(new) = parent {
            self.node_mut(new).unwrap().children.push(id);
            self.events.push(InstanceEvent {
                target: new,
                kind: InstanceEventKind::ChildAdded(id),
            });
        }
        self.events.push(InstanceEvent {
            target: id,
            kind: InstanceEventKind::AncestryChanged { parent, old_parent },
        });
        for target in new_ancestors {
            self.events.push(InstanceEvent {
                target,
                kind: InstanceEventKind::DescendantsAdded(Arc::clone(&moved)),
            });
        }
        Ok(())
    }

    pub(super) fn is_in_world(&self, start: Option<InstanceId>) -> bool {
        let mut cursor = start;
        while let Some(id) = cursor {
            let Some(node) = self.get(id) else {
                return false;
            };
            if node.class == ClassId::World {
                return true;
            }
            cursor = node.parent;
        }
        false
    }

    pub(super) fn ancestors(&self, start: Option<InstanceId>) -> Vec<InstanceId> {
        let mut out = Vec::new();
        let mut cursor = start;
        while let Some(id) = cursor {
            out.push(id);
            cursor = self.get(id).and_then(|n| n.parent);
        }
        out
    }

    pub fn children(&self, id: InstanceId) -> Vec<InstanceId> {
        self.get(id).map(|n| n.children.clone()).unwrap_or_default()
    }

    pub fn child_ids(&self, id: InstanceId) -> &[InstanceId] {
        self.get(id).map_or(&[], |node| node.children.as_slice())
    }

    pub fn descendants(&self, id: InstanceId) -> Vec<InstanceId> {
        self.walk_descendants(id).collect()
    }

    pub fn walk_descendants(&self, id: InstanceId) -> impl Iterator<Item = InstanceId> + '_ {
        let mut stack: Vec<InstanceId> = self.child_ids(id).iter().rev().copied().collect();
        std::iter::from_fn(move || {
            let next = stack.pop()?;
            stack.extend(self.child_ids(next).iter().rev());
            Some(next)
        })
    }

    pub(super) fn candidates(
        &self,
        id: InstanceId,
        recursive: bool,
    ) -> Box<dyn Iterator<Item = InstanceId> + '_> {
        if recursive {
            Box::new(self.walk_descendants(id))
        } else {
            Box::new(self.child_ids(id).iter().copied())
        }
    }

    pub fn find_first_child(
        &self,
        id: InstanceId,
        name: &str,
        recursive: bool,
    ) -> Option<InstanceId> {
        self.candidates(id, recursive)
            .find(|child| self.get(*child).is_some_and(|node| node.name == name))
    }

    pub fn find_first_child_of_class(
        &self,
        id: InstanceId,
        class: ClassId,
        recursive: bool,
    ) -> Option<InstanceId> {
        if !recursive {
            return self
                .child_ids(id)
                .iter()
                .copied()
                .find(|child| self.get(*child).is_some_and(|n| n.class == class));
        }
        self.candidates(id, recursive)
            .find(|child| self.get(*child).is_some_and(|n| n.class == class))
    }

    pub fn find_first_child_which_is_a(
        &self,
        id: InstanceId,
        class: &str,
        recursive: bool,
    ) -> Option<InstanceId> {
        self.candidates(id, recursive)
            .find(|child| self.get(*child).is_some_and(|n| n.class.is_a(class)))
    }

    pub fn find_first_ancestor(
        &self,
        id: InstanceId,
        query: AncestorQuery<'_>,
    ) -> Option<InstanceId> {
        let mut cursor = self.get(id)?.parent;
        while let Some(current) = cursor {
            let node = self.get(current)?;
            let matched = match query {
                AncestorQuery::Named(name) => node.name == name,
                AncestorQuery::OfClass(class) => node.class.name() == class,
                AncestorQuery::WhichIsA(class) => node.class.is_a(class),
            };
            if matched {
                return Some(current);
            }
            cursor = node.parent;
        }
        None
    }

    pub fn full_name(&self, id: InstanceId) -> Option<String> {
        let node = self.get(id)?;
        let mut names = vec![node.name.clone()];
        let mut cursor = node.parent;
        while let Some(parent) = cursor {
            let node = self.get(parent)?;
            if node.class == ClassId::DataModel && node.parent.is_none() {
                break;
            }
            names.push(node.name.clone());
            cursor = node.parent;
        }
        names.reverse();
        Some(names.join("."))
    }

    pub fn debug_id(&self, id: InstanceId) -> Option<String> {
        self.get(id).map(|n| n.guid.readable_debug_id())
    }

    pub fn typed_child(&self, id: InstanceId, class: ClassId, index: usize) -> Option<InstanceId> {
        self.child_ids(id)
            .iter()
            .copied()
            .filter(|child| self.get(*child).is_some_and(|n| n.class == class))
            .nth(index)
    }

    pub fn children_which_are_a(&self, id: InstanceId, class_name: &str) -> Vec<InstanceId> {
        self.child_ids(id)
            .iter()
            .copied()
            .filter(|child| self.get(*child).is_some_and(|n| n.class.is_a(class_name)))
            .collect()
    }

    pub fn is_in_save_scope(&self, id: InstanceId, filter: SaveFilter) -> bool {
        let Some(node) = self.get(id) else {
            return false;
        };
        if !node.archivable {
            return false;
        }
        match filter {
            SaveFilter::SaveAll => true,
            SaveFilter::SaveGame => true,
            SaveFilter::SaveWorld => !self.reflection_is_service(node.class),
        }
    }

    pub(super) fn reflection_is_service(&self, class: ClassId) -> bool {
        api::class_by_id(class).is_service()
    }

    pub fn clear_all_children(&mut self, id: InstanceId) -> Result<(), ArenaError> {
        for child in self.children(id) {
            self.destroy(child)?;
        }
        Ok(())
    }
}
