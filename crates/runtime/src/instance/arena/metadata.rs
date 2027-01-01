use super::*;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Census {
    pub(crate) instances: usize,
    pub(crate) parts: usize,
    pub(crate) tagged: usize,
    pub(crate) constraints: usize,
    pub(crate) players: usize,
    pub(crate) stats_items: Vec<InstanceId>,
}

impl InstanceArena {
    pub fn set_name(&mut self, id: InstanceId, name: String) -> Result<(), ArenaError> {
        let node = self.live(id).ok_or(ArenaError::Missing)?;
        if node.name == name {
            return Ok(());
        }
        let node = self.get_mut(id).ok_or(ArenaError::Missing)?;
        node.name = name;
        self.events.push(InstanceEvent {
            target: id,
            kind: InstanceEventKind::Changed("Name".into()),
        });
        Ok(())
    }

    pub fn is_valid_attribute_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 100
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !name.starts_with("AST")
    }

    pub fn attribute(&self, id: InstanceId, name: &str) -> Option<&Variant> {
        self.get(id)?.attributes.get(name)
    }

    pub fn attributes(&self, id: InstanceId) -> BTreeMap<String, Variant> {
        self.get(id)
            .map(|node| node.attributes.clone())
            .unwrap_or_default()
    }

    pub fn set_attribute(
        &mut self,
        id: InstanceId,
        name: &str,
        value: Variant,
    ) -> Result<(), ArenaError> {
        if !Self::is_valid_attribute_name(name) {
            return Err(ArenaError::InvalidAttributeName);
        }
        if !matches!(value, Variant::Nil) && AttributeValue::from_variant(&value).is_none() {
            return Err(ArenaError::InvalidAttributeValue);
        }
        let node = self.get_mut_beside_gui(id).ok_or(ArenaError::Missing)?;
        let changed = match value {
            Variant::Nil => node.attributes.remove(name).is_some(),
            value => node.attributes.insert(name.to_owned(), value.clone()) != Some(value),
        };
        if changed {
            self.note_metadata(id);
            self.events.push(InstanceEvent {
                target: id,
                kind: InstanceEventKind::AttributeChanged(name.to_owned()),
            });
        }
        Ok(())
    }

    pub fn has_tag(&self, id: InstanceId, tag: &str) -> bool {
        self.get(id).is_some_and(|node| node.tags.contains(tag))
    }

    pub fn tags(&self, id: InstanceId) -> Vec<String> {
        self.get(id)
            .map(|node| node.tags.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn tagged(&self, tag: &str) -> Vec<InstanceId> {
        self.tag_index
            .get(tag)
            .map(|ids| {
                ids.iter()
                    .copied()
                    .filter(|id| self.live(*id).is_some())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn each_tagged<'a>(&'a self, tag: &str) -> impl Iterator<Item = InstanceId> + 'a {
        self.tag_index
            .get(tag)
            .into_iter()
            .flatten()
            .copied()
            .filter(|id| self.live(*id).is_some())
    }

    pub(crate) fn census(&self) -> Census {
        use rayon::prelude::*;
        self.nodes
            .par_slices()
            .map(|slots| {
                let mut census = Census::default();
                for node in slots.iter().flatten().filter(|node| !node.destroyed) {
                    census.instances += 1;
                    census.tagged += usize::from(!node.tags.is_empty());
                    match &node.component {
                        InstanceComponent::Object(object) if object.in_world => census.parts += 1,
                        InstanceComponent::Constraint(_)
                        | InstanceComponent::PartLink(_)
                        | InstanceComponent::Joint(_) => census.constraints += 1,
                        _ => {}
                    }
                    match node.class {
                        ClassId::Player => census.players += 1,
                        ClassId::StatsItem => census.stats_items.push(node.id),
                        _ => {}
                    }
                }
                census
            })
            .reduce(Census::default, |mut left, right| {
                left.instances += right.instances;
                left.parts += right.parts;
                left.tagged += right.tagged;
                left.constraints += right.constraints;
                left.players += right.players;
                left.stats_items.extend(right.stats_items);
                left
            })
    }

    pub fn tag_revision(&self) -> u64 {
        self.tag_revision
    }

    pub(in crate::instance) fn tag_set(&self, tag: &str) -> Option<&BTreeSet<InstanceId>> {
        self.tag_index.get(tag)
    }

    pub fn all_tags(&self) -> Vec<String> {
        self.tag_index
            .iter()
            .filter(|(_, ids)| ids.iter().any(|id| self.live(*id).is_some()))
            .map(|(tag, _)| tag.clone())
            .collect()
    }

    pub fn add_tag(&mut self, id: InstanceId, tag: &str) -> Result<bool, ArenaError> {
        if tag.is_empty() {
            return Err(ArenaError::InvalidTagName);
        }
        let node = self.get_mut_beside_gui(id).ok_or(ArenaError::Missing)?;
        if !node.tags.insert(tag.to_owned()) {
            return Ok(false);
        }
        self.tag_index.entry(tag.to_owned()).or_default().insert(id);
        self.tag_revision = self.tag_revision.wrapping_add(1);
        self.note_metadata(id);
        self.events.push(InstanceEvent {
            target: id,
            kind: InstanceEventKind::TagAdded(tag.to_owned()),
        });
        Ok(true)
    }

    pub fn remove_tag(&mut self, id: InstanceId, tag: &str) -> Result<bool, ArenaError> {
        let node = self.get_mut_beside_gui(id).ok_or(ArenaError::Missing)?;
        if !node.tags.remove(tag) {
            return Ok(false);
        }
        self.unindex_tag(id, tag);
        self.note_metadata(id);
        self.events.push(InstanceEvent {
            target: id,
            kind: InstanceEventKind::TagRemoved(tag.to_owned()),
        });
        Ok(true)
    }

    pub fn remove_all_tags(&mut self, id: InstanceId) -> Result<(), ArenaError> {
        for tag in self.tags(id) {
            self.remove_tag(id, &tag)?;
        }
        Ok(())
    }

    pub(super) fn unindex_tag(&mut self, id: InstanceId, tag: &str) {
        self.tag_revision = self.tag_revision.wrapping_add(1);
        if let Some(ids) = self.tag_index.get_mut(tag) {
            ids.remove(&id);
            if ids.is_empty() {
                self.tag_index.remove(tag);
            }
        }
    }

    pub(super) fn unindex_all_tags(&mut self, id: InstanceId) {
        let tags = self
            .node(id)
            .map(|node| node.tags.iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for tag in tags {
            self.unindex_tag(id, &tag);
        }
    }
}
