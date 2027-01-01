use super::column::Column;
use super::schema::{ComponentKey, FieldValue};
use super::store::{ComponentStore, MissedRemovals};
use crate::instance::{InstanceArena, InstanceId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QueryError {
    NoDriver,
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDriver => f.write_str(
                "a query needs at least one component or tag to find instances by: a class \
                 filter (isA) only narrows what they find. To visit every instance of a class, \
                 use world:GetDescendants()",
            ),
        }
    }
}

impl std::error::Error for QueryError {}

#[derive(Debug, Default)]
struct Cache {
    stamp: Vec<u64>,
    generation: u64,
    ids: Vec<InstanceId>,
    rows: Vec<u32>,
    up_ids: Vec<InstanceId>,
}

#[derive(Debug, Default)]
pub struct Query {
    terms: usize,
    present: Vec<ComponentKey>,
    without: Vec<ComponentKey>,
    with_tags: Vec<String>,
    without_tags: Vec<String>,
    class: Option<String>,
    within: Option<InstanceId>,
    up: Vec<ComponentKey>,
    added: Vec<usize>,
    changed: Vec<usize>,
    last_run: u64,
    last_store: u64,
    cache: Cache,
}

impl Query {
    pub fn new(terms: impl IntoIterator<Item = ComponentKey>) -> Self {
        let present: Vec<ComponentKey> = terms.into_iter().collect();
        Self {
            terms: present.len(),
            present,
            ..Self::default()
        }
    }

    fn require(&mut self, key: ComponentKey) -> usize {
        match self.present.iter().position(|present| *present == key) {
            Some(index) => index,
            None => {
                self.present.push(key);
                self.cache.stamp.clear();
                self.present.len() - 1
            }
        }
    }

    pub fn with(mut self, key: ComponentKey) -> Self {
        self.require(key);
        self
    }

    pub fn without(mut self, key: ComponentKey) -> Self {
        self.without.push(key);
        self
    }

    pub fn with_tag(mut self, tag: &str) -> Self {
        self.with_tags.push(tag.to_owned());
        self
    }

    pub fn without_tag(mut self, tag: &str) -> Self {
        self.without_tags.push(tag.to_owned());
        self
    }

    pub fn is_a(mut self, class: &str) -> Self {
        self.class = Some(class.to_owned());
        self
    }

    pub fn within(mut self, ancestor: InstanceId) -> Self {
        self.within = Some(ancestor);
        self.cache.stamp.clear();
        self
    }

    pub fn up(mut self, key: ComponentKey) -> Self {
        self.up.push(key);
        self.cache.stamp.clear();
        self
    }

    pub fn up_terms(&self) -> usize {
        self.up.len()
    }

    pub fn matched_up(&self) -> &[InstanceId] {
        &self.cache.up_ids
    }

    pub fn added(mut self, key: ComponentKey) -> Self {
        let index = self.require(key);
        self.added.push(index);
        self
    }

    pub fn changed(mut self, key: ComponentKey) -> Self {
        let index = self.require(key);
        self.changed.push(index);
        self
    }

    pub fn last_run(&self) -> u64 {
        self.last_run
    }

    pub fn matched(&self) -> &[InstanceId] {
        &self.cache.ids
    }

    pub fn generation(&self) -> u64 {
        self.cache.generation
    }

    pub fn filtered(&self) -> bool {
        !self.added.is_empty() || !self.changed.is_empty()
    }

    pub fn iter<'a>(&'a mut self, arena: &'a InstanceArena) -> Result<QueryIter<'a>, QueryError> {
        let store = arena.components();
        let since = if self.last_store == store.store_id() {
            self.last_run
        } else {
            0
        };
        self.last_run = store.tick();
        self.last_store = store.store_id();
        self.iter_since(arena, since)
    }

    pub fn iter_since<'a>(
        &'a mut self,
        arena: &'a InstanceArena,
        since: u64,
    ) -> Result<QueryIter<'a>, QueryError> {
        if self.present.is_empty() && self.with_tags.is_empty() {
            return Err(QueryError::NoDriver);
        }
        self.refresh(arena);
        Ok(QueryIter {
            filtered: !self.added.is_empty() || !self.changed.is_empty(),
            query: self,
            store: arena.components(),
            since,
            next: 0,
        })
    }

    pub fn count(&mut self, arena: &InstanceArena) -> Result<usize, QueryError> {
        Ok(self.iter(arena)?.count())
    }

    pub fn first(&mut self, arena: &InstanceArena) -> Result<Option<InstanceId>, QueryError> {
        Ok(self.iter(arena)?.next().map(|row| row.id))
    }

    pub fn collect(&mut self, arena: &InstanceArena) -> Result<Vec<InstanceId>, QueryError> {
        Ok(self.iter(arena)?.map(|row| row.id).collect())
    }

    fn stamp(&self, arena: &InstanceArena) -> Vec<u64> {
        let store = arena.components();
        let mut stamp = Vec::with_capacity(self.present.len() + self.without.len() + 2);
        stamp.push(store.store_id());
        stamp.push(
            if self.with_tags.is_empty() && self.without_tags.is_empty() {
                0
            } else {
                arena.tag_revision()
            },
        );
        for key in self.present.iter().chain(&self.without).chain(&self.up) {
            stamp.push(if key.index() < store.key_count() {
                store.structure(*key)
            } else {
                u64::MAX
            });
        }
        if self.within.is_some() || !self.up.is_empty() {
            stamp.push(arena.topology_revision());
        }
        stamp
    }

    fn refresh(&mut self, arena: &InstanceArena) {
        let stamp = self.stamp(arena);
        if stamp == self.cache.stamp {
            return;
        }
        let store = arena.components();
        let known = |key: &ComponentKey| key.index() < store.key_count();
        let mut matches: Vec<(InstanceId, Vec<u32>, Vec<InstanceId>)> = Vec::new();
        if self.present.iter().chain(&self.up).all(known) {
            let component_driver = self
                .present
                .iter()
                .map(|key| (store.row_count(*key), *key))
                .min_by_key(|(count, _)| *count);
            let tag_driver = self
                .with_tags
                .iter()
                .map(|tag| (arena.tag_set(tag).map_or(0, |ids| ids.len()), tag))
                .min_by_key(|(count, _)| *count);
            let visit =
                |id: InstanceId,
                 slot: Option<u32>,
                 matches: &mut Vec<(InstanceId, Vec<u32>, Vec<InstanceId>)>| {
                    if let Some((rows, up)) = self.match_one(arena, id, slot) {
                        matches.push((id, rows, up));
                    }
                };
            match (component_driver, tag_driver) {
                (Some((count, key)), tag) if tag.is_none_or(|(tags, _)| count <= tags) => {
                    for (&id, &slot) in store.row_ids(key).iter().zip(store.row_slots(key)) {
                        visit(id, Some(slot), &mut matches);
                    }
                }
                (_, Some((_, tag))) => {
                    for &id in arena.tag_set(tag).into_iter().flatten() {
                        visit(id, None, &mut matches);
                    }
                }
                (_, None) => {}
            }
        }
        matches.sort_unstable_by_key(|(id, _, _)| *id);
        self.cache.generation += 1;
        self.cache.ids = matches.iter().map(|(id, _, _)| *id).collect();
        self.cache.up_ids = matches
            .iter()
            .flat_map(|(_, _, up)| up.iter().copied())
            .collect();
        self.cache.rows = matches.into_iter().flat_map(|(_, rows, _)| rows).collect();
        self.cache.stamp = stamp;
    }

    fn match_one(
        &self,
        arena: &InstanceArena,
        id: InstanceId,
        slot: Option<u32>,
    ) -> Option<(Vec<u32>, Vec<InstanceId>)> {
        let slot = match slot {
            Some(slot) => slot,
            None => arena.slot_of(id)? as u32,
        };
        let node = arena.node(id)?;
        if node.destroyed {
            return None;
        }
        let store = arena.components();
        let rows = self
            .present
            .iter()
            .map(|key| store.typed_row(*key, slot).map(|row| row as u32))
            .collect::<Option<Vec<u32>>>()?;
        if self
            .without
            .iter()
            .any(|key| store.typed_row(*key, slot).is_some())
        {
            return None;
        }
        if !self.with_tags.iter().all(|tag| node.tags.contains(tag))
            || self.without_tags.iter().any(|tag| node.tags.contains(tag))
        {
            return None;
        }
        if let Some(class) = &self.class
            && !node.class.is_a(class)
        {
            return None;
        }
        if let Some(ancestor) = self.within
            && (ancestor == id || !arena.is_descendant_of(id, ancestor))
        {
            return None;
        }
        let mut rows = rows;
        let mut up = Vec::with_capacity(self.up.len());
        for key in &self.up {
            let mut at = node.parent;
            let found = loop {
                let ancestor = at?;
                let ancestor_node = arena.node(ancestor)?;
                if let Some(row) = arena
                    .slot_of(ancestor)
                    .and_then(|slot| store.typed_row(*key, slot as u32))
                {
                    break (ancestor, row as u32);
                }
                at = ancestor_node.parent;
            };
            up.push(found.0);
            rows.push(found.1);
        }
        Some((rows, up))
    }
}

pub struct QueryIter<'a> {
    query: &'a Query,
    store: &'a ComponentStore,
    since: u64,
    next: usize,
    filtered: bool,
}

impl<'a> Iterator for QueryIter<'a> {
    type Item = QueryRow<'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let query = self.query;
        let stride = query.present.len() + query.up.len();
        let ups = query.up.len();
        while self.next < query.cache.ids.len() {
            let index = self.next;
            self.next += 1;
            let rows = &query.cache.rows[index * stride..(index + 1) * stride];
            let row = QueryRow {
                id: query.cache.ids[index],
                position: index,
                rows: &rows[..query.terms],
                terms: &query.present[..query.terms],
                up_rows: &rows[query.present.len()..],
                up_ids: &query.cache.up_ids[index * ups..(index + 1) * ups],
                up_terms: &query.up,
                store: self.store,
            };
            if !self.filtered {
                return Some(row);
            }
            let passes = |filters: &[usize], changed: bool| {
                filters.iter().all(|&term| {
                    let (added, written) = self
                        .store
                        .row_ticks(query.present[term], rows[term] as usize);
                    (if changed { written } else { added }) > self.since
                })
            };
            if passes(&query.added, false) && passes(&query.changed, true) {
                return Some(row);
            }
        }
        None
    }
}

#[derive(Clone, Copy)]
pub struct QueryRow<'a> {
    pub id: InstanceId,
    pub position: usize,
    rows: &'a [u32],
    terms: &'a [ComponentKey],
    up_rows: &'a [u32],
    up_ids: &'a [InstanceId],
    up_terms: &'a [ComponentKey],
    store: &'a ComponentStore,
}

impl QueryRow<'_> {
    #[inline]
    pub fn row(&self, term: usize) -> usize {
        self.rows[term] as usize
    }

    pub fn column(&self, term: usize, field: usize) -> Option<&Column> {
        self.store.column(self.terms[term], field)
    }

    pub fn get(&self, term: usize, field: usize) -> FieldValue {
        self.store.value(self.terms[term], self.row(term), field)
    }

    pub fn up(&self, term: usize) -> (InstanceId, usize) {
        (self.up_ids[term], self.up_rows[term] as usize)
    }

    pub fn up_get(&self, term: usize, field: usize) -> FieldValue {
        self.store
            .value(self.up_terms[term], self.up_rows[term] as usize, field)
    }

    #[inline]
    pub fn number(&self, term: usize, field: usize) -> Option<f64> {
        self.column(term, field)?
            .as_numbers()
            .map(|values| values[self.row(term)])
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RemovedReader {
    key: ComponentKey,
    last_run: u64,
    last_store: Option<u64>,
}

impl RemovedReader {
    pub fn new(key: ComponentKey) -> Self {
        Self {
            key,
            last_run: 0,
            last_store: None,
        }
    }

    pub fn starting_now(key: ComponentKey, arena: &InstanceArena) -> Self {
        let store = arena.components();
        Self {
            key,
            last_run: store.tick(),
            last_store: Some(store.store_id()),
        }
    }

    pub fn read(&mut self, arena: &InstanceArena) -> Result<Vec<InstanceId>, MissedRemovals> {
        let store = arena.components();
        let since = self.last_run;
        let previous = self.last_store.replace(store.store_id());
        self.last_run = store.tick();
        if previous.is_some_and(|previous| previous != store.store_id()) {
            return Err(MissedRemovals {
                floor: store.tick(),
            });
        }
        arena.components_removed_since(self.key, since)
    }
}
