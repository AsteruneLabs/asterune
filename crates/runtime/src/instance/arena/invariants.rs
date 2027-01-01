use super::*;

impl InstanceArena {
    pub fn check_invariants(&self) -> Result<(), String> {
        let mut live = 0usize;
        let mut destroyed = 0usize;
        for (slot, node) in self.nodes.iter().enumerate() {
            let Some(node) = node else {
                if !self.vacant.contains(&(slot as u32)) {
                    return Err(format!("slot {slot} is empty but not listed as vacant"));
                }
                continue;
            };
            if self.slot_of(node.id) != Some(slot) {
                return Err(format!(
                    "instance {} sits in slot {slot} but is not found there",
                    node.id
                ));
            }
            if node.id >= self.next_id {
                return Err(format!(
                    "instance {} is at or past next_id {}",
                    node.id, self.next_id
                ));
            }
            if node.destroyed {
                destroyed += 1;
                for tag in &node.tags {
                    if self
                        .tag_index
                        .get(tag)
                        .is_some_and(|ids| ids.contains(&node.id))
                    {
                        return Err(format!(
                            "destroyed instance {} is still indexed under tag {tag}",
                            node.id
                        ));
                    }
                }
                if let Some(unique_id) = node.unique_id
                    && self.unique_ids.get(&unique_id) == Some(&node.id)
                {
                    return Err(format!(
                        "destroyed instance {} still holds identity {unique_id:016x}",
                        node.id
                    ));
                }
                continue;
            }
            live += 1;
            if let Some(parent) = node.parent {
                let Some(parent_node) = self.node(parent) else {
                    return Err(format!(
                        "instance {} names a parent {parent} that does not exist",
                        node.id
                    ));
                };
                if parent_node.destroyed {
                    return Err(format!(
                        "live instance {} is under destroyed instance {parent}",
                        node.id
                    ));
                }
                if !parent_node.children.contains(&node.id) {
                    return Err(format!(
                        "instance {} is not among the children of its parent {parent}",
                        node.id
                    ));
                }
            }
            for child in &node.children {
                match self.node(*child) {
                    Some(child_node) if child_node.parent == Some(node.id) => {}
                    Some(_) => {
                        return Err(format!(
                            "child {child} of instance {} has another parent",
                            node.id
                        ));
                    }
                    None => {
                        return Err(format!(
                            "instance {} lists a child {child} that does not exist",
                            node.id
                        ));
                    }
                }
            }
            for tag in &node.tags {
                if !self
                    .tag_index
                    .get(tag)
                    .is_some_and(|ids| ids.contains(&node.id))
                {
                    return Err(format!(
                        "instance {} carries tag {tag} the index does not know",
                        node.id
                    ));
                }
            }
            if let Some(unique_id) = node.unique_id
                && self.unique_ids.get(&unique_id) != Some(&node.id)
            {
                return Err(format!(
                    "instance {} carries identity {unique_id:016x} the index does not know",
                    node.id
                ));
            }
        }
        for (tag, ids) in &self.tag_index {
            for id in ids {
                let Some(node) = self.live(*id) else {
                    return Err(format!("tag {tag} indexes {id}, which is not alive"));
                };
                if !node.tags.contains(tag) {
                    return Err(format!("tag {tag} indexes {id}, which does not carry it"));
                }
            }
        }
        for (unique_id, id) in self.unique_ids.iter() {
            let Some(node) = self.live(*id) else {
                return Err(format!(
                    "identity {unique_id:016x} names {id}, which is not alive"
                ));
            };
            if node.unique_id != Some(*unique_id) {
                return Err(format!(
                    "identity {unique_id:016x} names {id}, which carries another"
                ));
            }
        }
        if destroyed != self.destroyed_count {
            return Err(format!(
                "{destroyed} tombstones, but destroyed_count is {}",
                self.destroyed_count
            ));
        }
        if live != self.len() {
            return Err(format!(
                "{live} live instances, but len() is {}",
                self.len()
            ));
        }
        self.components.check(|slot| {
            self.nodes
                .get(slot as usize)?
                .as_ref()
                .map(|node| (node.id, node.class))
        })
    }
}
