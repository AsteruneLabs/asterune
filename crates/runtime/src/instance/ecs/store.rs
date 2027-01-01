use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::value::RawValue;

use super::column::Column;
use super::schema::{ComponentDef, ComponentError, ComponentKey, FieldValue};
use crate::instance::{ClassId, InstanceId};

const ABSENT: u32 = u32::MAX;

pub const REMOVAL_LOG_LIMIT: usize = 1 << 14;

static NEXT_STORE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MissedRemovals {
    pub floor: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MigrationReport {
    pub rows: usize,
    pub dropped_fields: usize,
    pub reset_fields: usize,
    pub unreadable: usize,
    pub disallowed: usize,
    pub lost: Vec<LostValue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LostValue {
    pub id: InstanceId,
    pub loss: Loss,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Loss {
    Dropped,
    Reset,
    Unreadable,
    Disallowed,
}

pub const LOST_KEPT: usize = 256;

impl MigrationReport {
    fn lose(&mut self, id: InstanceId, loss: Loss, reason: impl FnOnce() -> String) {
        *match loss {
            Loss::Dropped => &mut self.dropped_fields,
            Loss::Reset => &mut self.reset_fields,
            Loss::Unreadable => &mut self.unreadable,
            Loss::Disallowed => &mut self.disallowed,
        } += 1;
        if self.lost.len() < LOST_KEPT {
            let reason = reason();
            self.lost.push(LostValue { id, loss, reason });
        }
    }
}

fn unreadable(component: &str, raw: &RawValue, error: &serde_json::Error) -> String {
    let fields: BTreeMap<String, &RawValue> = serde_json::from_str(raw.get()).unwrap_or_default();
    let said = |error: &serde_json::Error| {
        let text = error.to_string();
        let end = text.rfind(" at line ").unwrap_or(text.len());
        text[..end].to_owned()
    };
    fields
        .iter()
        .find_map(|(name, value)| {
            let error = serde_json::from_str::<FieldValue>(value.get()).err()?;
            let saved: String = value.get().split_whitespace().collect::<Vec<_>>().join(" ");
            let short: String = saved.chars().take(60).collect();
            let cut = if short.len() < saved.len() { "…" } else { "" };
            Some(format!(
                "{component}.{name}: {} in {short}{cut}",
                said(&error)
            ))
        })
        .unwrap_or_else(|| format!("{component}: {}", said(error)))
}

pub(crate) const VERSION_FIELD: &str = "__version";

#[derive(Clone, Debug, PartialEq)]
pub struct PendingMigration {
    pub id: InstanceId,
    pub from: u32,
    pub saved: BTreeMap<String, FieldValue>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Referrer {
    pub holder: InstanceId,
    pub key: ComponentKey,
    pub field: u8,
}

#[derive(Clone, Debug)]
pub(crate) enum Incoming {
    Typed(BTreeMap<String, FieldValue>),
    Raw(Box<RawValue>),
}

#[derive(Clone, Debug, Default)]
struct Rows {
    sparse: Vec<u32>,
    slots: Vec<u32>,
    ids: Vec<InstanceId>,
}

impl Rows {
    #[inline]
    fn get(&self, slot: u32) -> Option<usize> {
        match self.sparse.get(slot as usize) {
            Some(&row) if row != ABSENT => Some(row as usize),
            _ => None,
        }
    }

    fn insert(&mut self, slot: u32, id: InstanceId) -> usize {
        let index = slot as usize;
        if index >= self.sparse.len() {
            self.sparse.resize(index + 1, ABSENT);
        }
        debug_assert_eq!(self.sparse[index], ABSENT, "slot {slot} already has a row");
        let row = self.ids.len();
        self.sparse[index] = row as u32;
        self.slots.push(slot);
        self.ids.push(id);
        row
    }

    fn remove(&mut self, slot: u32) -> Option<usize> {
        let row = self.get(slot)?;
        self.sparse[slot as usize] = ABSENT;
        self.slots.swap_remove(row);
        self.ids.swap_remove(row);
        if let Some(&moved) = self.slots.get(row) {
            self.sparse[moved as usize] = row as u32;
        }
        Some(row)
    }

    fn clear(&mut self) {
        self.sparse.clear();
        self.slots.clear();
        self.ids.clear();
    }

    fn len(&self) -> usize {
        self.ids.len()
    }
}

#[derive(Clone, Debug)]
struct Shared<T: Clone>(Arc<T>);

impl<T: Clone> Shared<T> {
    fn new(value: T) -> Self {
        Self(Arc::new(value))
    }

    fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T: Clone> std::ops::Deref for Shared<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for Shared<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ComponentSet {
    name: Arc<str>,
    def: Option<Arc<ComponentDef>>,
    rows: Rows,
    columns: Vec<Column>,
    added: Vec<u64>,
    changed: Vec<u64>,
    dirty: Vec<u64>,
    orphans: Rows,
    raw: Vec<Box<RawValue>>,
    removed: Vec<(InstanceId, u64)>,
    removed_floor: u64,
    structure: u64,
    observed: bool,
    pending: Vec<PendingMigration>,
}

impl ComponentSet {
    fn new(name: Arc<str>) -> Self {
        Self {
            name,
            def: None,
            rows: Rows::default(),
            columns: Vec::new(),
            added: Vec::new(),
            changed: Vec::new(),
            dirty: Vec::new(),
            orphans: Rows::default(),
            raw: Vec::new(),
            removed: Vec::new(),
            removed_floor: 0,
            structure: 0,
            observed: false,
            pending: Vec::new(),
        }
    }

    fn full_mask(&self) -> u64 {
        let fields = self.columns.len();
        if fields >= 64 {
            u64::MAX
        } else {
            (1u64 << fields) - 1
        }
    }

    fn row_values(&self, row: usize) -> BTreeMap<String, FieldValue> {
        let def = self.def.as_ref().expect("typed rows have a definition");
        def.fields
            .iter()
            .zip(&self.columns)
            .map(|(field, column)| (field.name.clone(), column.get(row, &field.ty)))
            .collect()
    }

    fn remove_typed_row(&mut self, slot: u32) -> Option<InstanceId> {
        let id = self.rows.get(slot).map(|row| self.rows.ids[row])?;
        let row = self.rows.remove(slot).expect("just found");
        for column in &mut self.columns {
            column.swap_remove(row);
        }
        self.added.swap_remove(row);
        self.changed.swap_remove(row);
        self.dirty.swap_remove(row);
        Some(id)
    }

    fn remove_orphan_row(&mut self, slot: u32) -> bool {
        match self.orphans.remove(slot) {
            Some(row) => {
                self.raw.swap_remove(row);
                true
            }
            None => false,
        }
    }

    fn log_removal(&mut self, id: InstanceId, tick: u64) {
        if self.removed.len() >= REMOVAL_LOG_LIMIT {
            let cut = self.removed.len() - REMOVAL_LOG_LIMIT / 2;
            self.removed_floor = self.removed[cut - 1].1;
            self.removed.drain(..cut);
        }
        self.removed.push((id, tick));
    }
}

#[derive(Debug)]
pub struct ComponentStore {
    id: u64,
    sets: Vec<Shared<ComponentSet>>,
    by_name: HashMap<Arc<str>, ComponentKey>,
    tick: u64,
    structure: u64,
    names_revision: u64,
    referrers: HashMap<InstanceId, Vec<Referrer>>,
    pub(crate) registry: super::definition::Registry,
}

impl Default for ComponentStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ComponentStore {
    pub fn new() -> Self {
        Self {
            id: NEXT_STORE.fetch_add(1, Ordering::Relaxed),
            sets: Vec::new(),
            by_name: HashMap::new(),
            tick: 0,
            structure: 0,
            names_revision: 0,
            referrers: HashMap::new(),
            registry: Default::default(),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    #[doc(hidden)]
    pub fn store_id(&self) -> u64 {
        self.id
    }

    pub(crate) fn differing_holders(
        &self,
        other: &ComponentStore,
    ) -> Option<std::collections::BTreeSet<InstanceId>> {
        if self.sets.len() == other.sets.len()
            && self
                .sets
                .iter()
                .zip(&other.sets)
                .all(|(mine, theirs)| mine.ptr_eq(theirs))
        {
            return None;
        }
        let mut holders = std::collections::BTreeSet::new();
        for index in 0..self.sets.len().max(other.sets.len()) {
            let (mine, theirs) = (self.sets.get(index), other.sets.get(index));
            if let (Some(mine), Some(theirs)) = (mine, theirs)
                && mine.ptr_eq(theirs)
            {
                continue;
            }
            for set in [mine, theirs].into_iter().flatten() {
                holders.extend(set.rows.ids.iter().copied());
                holders.extend(set.orphans.ids.iter().copied());
            }
        }
        Some(holders)
    }

    pub(crate) fn share(&self) -> Self {
        Self {
            id: NEXT_STORE.fetch_add(1, Ordering::Relaxed),
            sets: self.sets.clone(),
            by_name: self.by_name.clone(),
            tick: self.tick,
            structure: self.structure,
            names_revision: self.names_revision,
            referrers: self.referrers.clone(),
            registry: self.registry.clone(),
        }
    }

    #[inline]
    #[doc(hidden)]
    pub fn names_revision(&self) -> u64 {
        self.names_revision
    }

    pub fn key(&self, name: &str) -> Option<ComponentKey> {
        self.by_name.get(name).copied()
    }

    pub fn keys(&self) -> impl Iterator<Item = ComponentKey> + '_ {
        (0..self.sets.len()).map(|index| ComponentKey(index as u32))
    }

    pub fn key_count(&self) -> usize {
        self.sets.len()
    }

    pub fn defined(&self) -> Vec<ComponentKey> {
        let mut keys: Vec<ComponentKey> = self
            .keys()
            .filter(|key| self.sets[key.index()].def.is_some())
            .collect();
        keys.sort_by(|a, b| self.name(*a).cmp(self.name(*b)));
        keys
    }

    pub fn name(&self, key: ComponentKey) -> &str {
        &self.sets[key.index()].name
    }

    pub fn definition(&self, key: ComponentKey) -> Option<&Arc<ComponentDef>> {
        self.sets.get(key.index())?.def.as_ref()
    }

    pub fn row_count(&self, key: ComponentKey) -> usize {
        self.sets[key.index()].rows.len()
    }

    pub fn column(&self, key: ComponentKey, field: usize) -> Option<&Column> {
        self.sets.get(key.index())?.columns.get(field)
    }

    pub(crate) fn structure(&self, key: ComponentKey) -> u64 {
        self.sets[key.index()].structure
    }

    #[inline]
    #[doc(hidden)]
    pub fn typed_row(&self, key: ComponentKey, slot: u32) -> Option<usize> {
        self.sets.get(key.index())?.rows.get(slot)
    }

    pub(crate) fn orphan_row(&self, key: ComponentKey, slot: u32) -> Option<usize> {
        self.sets.get(key.index())?.orphans.get(slot)
    }

    pub(crate) fn row_ids(&self, key: ComponentKey) -> &[InstanceId] {
        &self.sets[key.index()].rows.ids
    }

    pub(crate) fn orphan_ids(&self, key: ComponentKey) -> &[InstanceId] {
        &self.sets[key.index()].orphans.ids
    }

    pub(crate) fn row_slots(&self, key: ComponentKey) -> &[u32] {
        &self.sets[key.index()].rows.slots
    }

    pub(crate) fn row_ticks(&self, key: ComponentKey, row: usize) -> (u64, u64) {
        let set = &self.sets[key.index()];
        (set.added[row], set.changed[row])
    }

    #[doc(hidden)]
    pub fn value(&self, key: ComponentKey, row: usize, field: usize) -> FieldValue {
        let set = &self.sets[key.index()];
        let def = set.def.as_ref().expect("typed rows have a definition");
        set.columns[field].get(row, &def.fields[field].ty)
    }

    pub(crate) fn raw(&self, key: ComponentKey, row: usize) -> &RawValue {
        &self.sets[key.index()].raw[row]
    }

    fn next_tick(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }

    fn touch_structure(&mut self, key: ComponentKey) {
        self.structure += 1;
        self.sets[key.index()].structure = self.structure;
    }

    pub(crate) fn key_or_insert(&mut self, name: &str) -> ComponentKey {
        if let Some(key) = self.by_name.get(name) {
            return *key;
        }
        let key = ComponentKey(self.sets.len() as u32);
        let name: Arc<str> = Arc::from(name);
        self.sets
            .push(Shared::new(ComponentSet::new(Arc::clone(&name))));
        self.by_name.insert(name, key);
        key
    }

    pub(crate) fn push_typed(
        &mut self,
        key: ComponentKey,
        slot: u32,
        id: InstanceId,
        values: &[FieldValue],
        added: Option<u64>,
    ) -> usize {
        let tick = self.next_tick();
        let set = &mut self.sets[key.index()];
        let def = Arc::clone(set.def.as_ref().expect("typed rows have a definition"));
        let row = set.rows.insert(slot, id);
        for ((column, field), value) in set.columns.iter_mut().zip(&def.fields).zip(values) {
            column.push(&field.ty, value);
        }
        set.added.push(added.unwrap_or(tick));
        set.changed.push(tick);
        let mask = set.full_mask();
        set.dirty.push(mask);
        self.touch_structure(key);
        self.index_row(key, row, true);
        row
    }

    fn index_row(&mut self, key: ComponentKey, row: usize, add: bool) {
        let Self {
            sets, referrers, ..
        } = self;
        let set = &sets[key.index()];
        let holder = set.rows.ids[row];
        for (field, column) in set.columns.iter().enumerate() {
            let Column::Ref(targets) = column else {
                continue;
            };
            if let Some(target) = targets[row] {
                let referrer = Referrer {
                    holder,
                    key,
                    field: field as u8,
                };
                if add {
                    referrers.entry(target).or_default().push(referrer);
                } else {
                    unindex(referrers, target, referrer);
                }
            }
        }
    }

    fn unindex_set(&mut self, key: ComponentKey) {
        for row in 0..self.sets[key.index()].rows.len() {
            self.index_row(key, row, false);
        }
    }

    fn drop_typed_row(&mut self, key: ComponentKey, slot: u32) -> Option<InstanceId> {
        let row = self.sets[key.index()].rows.get(slot)?;
        self.index_row(key, row, false);
        self.sets[key.index()].remove_typed_row(slot)
    }

    pub fn referrers(&self, target: InstanceId) -> &[Referrer] {
        self.referrers.get(&target).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn targets_at(&self, slot: u32) -> Vec<InstanceId> {
        let mut out = Vec::new();
        for set in &self.sets {
            if let Some(row) = set.rows.get(slot) {
                for column in &set.columns {
                    if let Column::Ref(targets) = column
                        && let Some(target) = targets[row]
                    {
                        out.push(target);
                    }
                }
            } else if let Some(row) = set.orphans.get(slot) {
                out.extend(super::refs::json_targets(&set.raw[row]));
            }
        }
        out
    }

    pub(crate) fn remap_refs_at(
        &mut self,
        slot: u32,
        map: &mut dyn FnMut(InstanceId) -> Option<InstanceId>,
    ) {
        for index in 0..self.sets.len() {
            let key = ComponentKey(index as u32);
            if let Some(row) = self.sets[index].rows.get(slot) {
                for field in 0..self.sets[index].columns.len() {
                    let Column::Ref(targets) = &self.sets[index].columns[field] else {
                        continue;
                    };
                    let Some(target) = targets[row] else {
                        continue;
                    };
                    let next = map(target);
                    if next != Some(target) {
                        self.set_field(key, row, field, &FieldValue::Ref(next));
                    }
                }
            } else if let Some(row) = self.sets[index].orphans.get(slot)
                && let Some(next) = super::refs::remap_json(&self.sets[index].raw[row], map)
            {
                self.sets[index].raw[row] = next;
            }
        }
    }

    pub(crate) fn set_field(
        &mut self,
        key: ComponentKey,
        row: usize,
        field: usize,
        value: &FieldValue,
    ) -> bool {
        let set: &mut ComponentSet = &mut self.sets[key.index()];
        let def = set.def.as_ref().expect("typed rows have a definition");
        let before = match &set.columns[field] {
            Column::Ref(targets) => Some(targets[row]),
            _ => None,
        };
        if !set.columns[field].set(row, &def.fields[field].ty, value) {
            return false;
        }
        self.tick += 1;
        set.changed[row] = self.tick;
        set.dirty[row] |= 1u64 << field;
        if let Some(before) = before {
            let referrer = Referrer {
                holder: set.rows.ids[row],
                key,
                field: field as u8,
            };
            if let Some(target) = before {
                unindex(&mut self.referrers, target, referrer);
            }
            if let FieldValue::Ref(Some(target)) = value {
                self.referrers.entry(*target).or_default().push(referrer);
            }
        }
        true
    }

    pub(crate) fn remove_typed(&mut self, key: ComponentKey, slot: u32) -> bool {
        let Some(id) = self.drop_typed_row(key, slot) else {
            return false;
        };
        let tick = self.next_tick();
        self.sets[key.index()].log_removal(id, tick);
        self.touch_structure(key);
        true
    }

    pub(crate) fn push_orphan(
        &mut self,
        key: ComponentKey,
        slot: u32,
        id: InstanceId,
        raw: Box<RawValue>,
    ) {
        let set = &mut self.sets[key.index()];
        set.orphans.insert(slot, id);
        set.raw.push(raw);
    }

    pub(crate) fn remove_orphan(&mut self, key: ComponentKey, slot: u32) -> bool {
        self.sets[key.index()].remove_orphan_row(slot)
    }

    pub(crate) fn note_destroyed(&mut self, slot: u32, id: InstanceId) -> Vec<ComponentKey> {
        let mut observed = Vec::new();
        for index in 0..self.sets.len() {
            if self.sets[index].rows.get(slot).is_some() {
                let tick = self.next_tick();
                self.sets[index].log_removal(id, tick);
                self.touch_structure(ComponentKey(index as u32));
                if self.sets[index].observed {
                    observed.push(ComponentKey(index as u32));
                }
            }
        }
        observed
    }

    pub fn observe(&mut self, key: ComponentKey) {
        if let Some(set) = self.sets.get_mut(key.index()) {
            set.observed = true;
        }
    }

    #[inline]
    pub fn is_observed(&self, key: ComponentKey) -> bool {
        self.sets.get(key.index()).is_some_and(|set| set.observed)
    }

    pub(crate) fn free_slot(&mut self, slot: u32) {
        for index in 0..self.sets.len() {
            let typed = self
                .drop_typed_row(ComponentKey(index as u32), slot)
                .is_some();
            let orphan = self.sets[index].remove_orphan_row(slot);
            if typed || orphan {
                self.touch_structure(ComponentKey(index as u32));
            }
        }
    }

    pub(crate) fn forget_removals(&mut self, ids: Range<InstanceId>) {
        for set in &mut self.sets {
            set.removed.retain(|(id, _)| !ids.contains(id));
        }
    }

    pub(crate) fn incoming_at(&self, slot: u32) -> Vec<(Arc<str>, Incoming)> {
        let mut out = Vec::new();
        for set in &self.sets {
            if let Some(row) = set.rows.get(slot) {
                out.push((Arc::clone(&set.name), Incoming::Typed(set.row_values(row))));
            } else if let Some(row) = set.orphans.get(slot) {
                out.push((Arc::clone(&set.name), Incoming::Raw(set.raw[row].clone())));
            }
        }
        out
    }

    pub(crate) fn wire_at(&self, slot: u32) -> BTreeMap<String, Box<RawValue>> {
        let mut out = BTreeMap::new();
        for set in &self.sets {
            if let Some(row) = set.rows.get(slot) {
                let mut values = set.row_values(row);
                let version = set.def.as_ref().map_or(1, |def| def.version());
                if version > 1 {
                    values.insert(
                        VERSION_FIELD.to_owned(),
                        FieldValue::Int(i64::from(version)),
                    );
                }
                let json = serde_json::value::to_raw_value(&values)
                    .expect("field values are always representable as JSON");
                out.insert(set.name.to_string(), json);
            } else if let Some(row) = set.orphans.get(slot) {
                out.insert(set.name.to_string(), set.raw[row].clone());
            }
        }
        out
    }

    pub(crate) fn copy_within(&mut self, from: u32, to: u32, id: InstanceId) {
        for index in 0..self.sets.len() {
            let key = ComponentKey(index as u32);
            let set = &self.sets[index];
            if let Some(row) = set.rows.get(from) {
                let values: Vec<FieldValue> = (0..set.columns.len())
                    .map(|field| self.value(key, row, field))
                    .collect();
                self.push_typed(key, to, id, &values, None);
            } else if let Some(row) = set.orphans.get(from) {
                let raw = set.raw[row].clone();
                self.push_orphan(key, to, id, raw);
            }
        }
    }

    pub(crate) fn replace_rows(&mut self, from: u32, to: u32, id: InstanceId, class: ClassId) {
        let mut report = MigrationReport::default();
        for index in 0..self.sets.len() {
            let key = ComponentKey(index as u32);
            let set = &self.sets[index];
            let source = match (set.rows.get(from), set.orphans.get(from)) {
                (Some(row), _) => Some(Incoming::Typed(set.row_values(row))),
                (None, Some(row)) => Some(Incoming::Raw(set.raw[row].clone())),
                (None, None) => None,
            };
            let target_row = set.rows.get(to);
            match (source, target_row) {
                (Some(Incoming::Typed(_)), Some(row)) => {
                    let from_row = self.sets[index].rows.get(from).expect("typed");
                    for field in 0..self.sets[index].columns.len() {
                        let value = self.value(key, from_row, field);
                        self.set_field(key, row, field, &value);
                    }
                }
                (source, _) => {
                    if target_row.is_some() {
                        self.remove_typed(key, to);
                    }
                    if self.sets[index].remove_orphan_row(to) {
                        self.touch_structure(key);
                    }
                    if let Some(incoming) = source {
                        self.place(key, to, id, class, incoming, None, &mut report);
                    }
                }
            }
        }
    }

    pub(crate) fn insert_incoming(
        &mut self,
        slot: u32,
        id: InstanceId,
        class: ClassId,
        name: &str,
        incoming: Incoming,
        report: &mut MigrationReport,
    ) {
        let key = self.key_or_insert(name);
        self.place(key, slot, id, class, incoming, None, report);
    }

    fn place(
        &mut self,
        key: ComponentKey,
        slot: u32,
        id: InstanceId,
        class: ClassId,
        incoming: Incoming,
        added: Option<u64>,
        report: &mut MigrationReport,
    ) {
        let def = self.sets[key.index()].def.clone();
        let Some(def) = def.filter(|def| def.allows(class)) else {
            if let Some(def) = &self.sets[key.index()].def {
                report.lose(id, Loss::Disallowed, || {
                    format!("{} does not go on a {}", def.name, class.name())
                });
            }
            let raw = match incoming {
                Incoming::Raw(raw) => raw,
                Incoming::Typed(values) => serde_json::value::to_raw_value(&values)
                    .expect("field values are always representable as JSON"),
            };
            self.push_orphan(key, slot, id, raw);
            return;
        };
        let (mut values, saved_raw): (BTreeMap<String, FieldValue>, bool) = match incoming {
            Incoming::Typed(values) => (values, false),
            Incoming::Raw(raw) => match serde_json::from_str(raw.get()) {
                Ok(values) => (values, true),
                Err(error) => {
                    report.lose(id, Loss::Unreadable, || unreadable(&def.name, &raw, &error));
                    self.push_orphan(key, slot, id, raw);
                    return;
                }
            },
        };
        let from = match values.remove(VERSION_FIELD) {
            Some(FieldValue::Int(version)) => u32::try_from(version.max(1)).unwrap_or(1),
            _ if saved_raw => 1,
            _ => def.version(),
        };
        if from < def.version() {
            self.sets[key.index()].pending.push(PendingMigration {
                id,
                from,
                saved: values.clone(),
            });
        }
        let values = adopt(id, &def, values, report);
        self.push_typed(key, slot, id, &values, added);
        report.rows += 1;
    }

    pub(crate) fn define(
        &mut self,
        def: ComponentDef,
        node_at: impl Fn(u32) -> (InstanceId, ClassId),
    ) -> Result<(ComponentKey, MigrationReport), ComponentError> {
        def.validate()?;
        let key = self.key_or_insert(&def.name);
        self.unindex_set(key);
        let mut incoming: Vec<(u32, Option<u64>, Incoming)> = Vec::new();
        {
            let set = &mut self.sets[key.index()];
            let old_version = set.def.as_ref().map(|old| old.version());
            for row in 0..set.rows.len() {
                let mut values = set.row_values(row);
                if let Some(old_version) = old_version.filter(|old| *old != def.version()) {
                    values.insert(
                        VERSION_FIELD.to_owned(),
                        FieldValue::Int(i64::from(old_version)),
                    );
                }
                incoming.push((
                    set.rows.slots[row],
                    Some(set.added[row]),
                    Incoming::Typed(values),
                ));
            }
            for row in 0..set.orphans.len() {
                incoming.push((
                    set.orphans.slots[row],
                    None,
                    Incoming::Raw(set.raw[row].clone()),
                ));
            }
            set.rows.clear();
            set.orphans.clear();
            set.raw.clear();
            set.added.clear();
            set.changed.clear();
            set.dirty.clear();
            set.columns = def
                .fields
                .iter()
                .map(|field| Column::for_type(&field.ty))
                .collect();
            set.def = Some(Arc::new(def.clone()));
        }
        for old in &def.options.renamed_from {
            let Some(old_key) = self.key(old).filter(|old_key| *old_key != key) else {
                continue;
            };
            let slots: Vec<u32> = self.sets[old_key.index()].orphans.slots.clone();
            for slot in slots {
                if incoming.iter().any(|(taken, _, _)| *taken == slot) {
                    continue;
                }
                let old_set = &mut self.sets[old_key.index()];
                let row = old_set.orphans.get(slot).expect("listed");
                let raw = old_set.raw[row].clone();
                old_set.remove_orphan_row(slot);
                incoming.push((slot, None, Incoming::Raw(raw)));
            }
            self.touch_structure(old_key);
        }
        incoming.sort_by_key(|(slot, _, _)| *slot);
        let mut report = MigrationReport::default();
        for (slot, added, row) in incoming {
            let (id, class) = node_at(slot);
            self.place(key, slot, id, class, row, added, &mut report);
        }
        self.touch_structure(key);
        Ok((key, report))
    }

    pub fn pending_migrations(&self, key: ComponentKey) -> usize {
        self.sets
            .get(key.index())
            .map_or(0, |set| set.pending.len())
    }

    pub(crate) fn take_pending_migrations(&mut self, key: ComponentKey) -> Vec<PendingMigration> {
        match self.sets.get_mut(key.index()) {
            Some(set) if !set.pending.is_empty() => std::mem::take(&mut set.pending),
            _ => Vec::new(),
        }
    }

    pub(crate) fn rename(&mut self, key: ComponentKey, to: &str) -> bool {
        if self.by_name.contains_key(to) {
            return false;
        }
        self.names_revision += 1;
        let set = &mut self.sets[key.index()];
        self.by_name.remove(&set.name);
        let name: Arc<str> = Arc::from(to);
        set.name = Arc::clone(&name);
        if let Some(def) = &set.def {
            let mut renamed = (**def).clone();
            renamed.name = to.to_owned();
            set.def = Some(Arc::new(renamed));
        }
        self.by_name.insert(name, key);
        self.touch_structure(key);
        true
    }

    pub(crate) fn undefine(&mut self, key: ComponentKey) {
        if self.sets[key.index()].def.is_none() {
            return;
        }
        self.unindex_set(key);
        let set = &mut self.sets[key.index()];
        let rows: Vec<(u32, InstanceId, Box<RawValue>)> = (0..set.rows.len())
            .map(|row| {
                let raw = serde_json::value::to_raw_value(&set.row_values(row))
                    .expect("field values are always representable as JSON");
                (set.rows.slots[row], set.rows.ids[row], raw)
            })
            .collect();
        set.rows.clear();
        set.columns.clear();
        set.added.clear();
        set.changed.clear();
        set.dirty.clear();
        set.def = None;
        for (slot, id, raw) in rows {
            let tick = self.next_tick();
            self.sets[key.index()].log_removal(id, tick);
            self.push_orphan(key, slot, id, raw);
        }
        self.touch_structure(key);
    }

    pub fn removed_since(
        &self,
        key: ComponentKey,
        since: u64,
    ) -> Result<Vec<InstanceId>, MissedRemovals> {
        let set = &self.sets[key.index()];
        if since < set.removed_floor {
            return Err(MissedRemovals {
                floor: set.removed_floor,
            });
        }
        let start = set.removed.partition_point(|(_, tick)| *tick <= since);
        let mut ids: Vec<InstanceId> = set.removed[start..].iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }

    pub(crate) fn take_dirty(
        &mut self,
        key: ComponentKey,
        live: impl Fn(u32) -> bool,
    ) -> Vec<(InstanceId, u64)> {
        let set = &mut self.sets[key.index()];
        let mut out = Vec::new();
        for row in 0..set.rows.len() {
            if set.dirty[row] != 0 && live(set.rows.slots[row]) {
                out.push((set.rows.ids[row], std::mem::take(&mut set.dirty[row])));
            }
        }
        out.sort_unstable_by_key(|(id, _)| *id);
        out
    }

    pub(crate) fn check(
        &self,
        node_at: impl Fn(u32) -> Option<(InstanceId, ClassId)>,
    ) -> Result<(), String> {
        for (index, set) in self.sets.iter().enumerate() {
            let name = &set.name;
            if self.by_name.get(name) != Some(&ComponentKey(index as u32)) {
                return Err(format!("component {name} is not found under its own name"));
            }
            for (label, rows) in [("row", &set.rows), ("orphan row", &set.orphans)] {
                if rows.slots.len() != rows.ids.len() {
                    return Err(format!(
                        "component {name}'s {label}s have mismatched slots and ids"
                    ));
                }
                let occupied = rows.sparse.iter().filter(|row| **row != ABSENT).count();
                if occupied != rows.len() {
                    return Err(format!(
                        "component {name} indexes {occupied} {label}s but holds {}",
                        rows.len()
                    ));
                }
                for (row, (&slot, &id)) in rows.slots.iter().zip(&rows.ids).enumerate() {
                    if rows.get(slot) != Some(row) {
                        return Err(format!(
                            "component {name}'s {label} {row} for instance {id} is not found at \
                             its slot {slot}"
                        ));
                    }
                    let Some((holder, class)) = node_at(slot) else {
                        return Err(format!(
                            "component {name} has a {label} for instance {id} in slot {slot}, \
                             which is vacant"
                        ));
                    };
                    if holder != id {
                        return Err(format!(
                            "component {name} has a {label} for instance {id} in slot {slot}, \
                             which holds instance {holder}"
                        ));
                    }
                    if label == "row"
                        && let Some(def) = &set.def
                        && !def.allows(class)
                    {
                        return Err(format!(
                            "instance {id} is a {}, which {name}'s `on` does not allow",
                            class.name()
                        ));
                    }
                }
            }
            for &slot in &set.rows.slots {
                if set.orphans.get(slot).is_some() {
                    return Err(format!(
                        "slot {slot} holds both a row and an orphan row of {name}"
                    ));
                }
            }
            if set.raw.len() != set.orphans.len() {
                return Err(format!(
                    "component {name}'s orphan values do not match its orphan rows"
                ));
            }
            match &set.def {
                None if set.rows.len() > 0 => {
                    return Err(format!("component {name} has typed rows and no definition"));
                }
                Some(def) if set.columns.len() != def.fields.len() => {
                    return Err(format!(
                        "component {name} has {} columns for {} fields",
                        set.columns.len(),
                        def.fields.len()
                    ));
                }
                _ => {}
            }
            let rows = set.rows.len();
            if let Some(column) = set.columns.iter().find(|column| column.len() != rows) {
                return Err(format!(
                    "a column of {name} has {} values for {rows} rows",
                    column.len()
                ));
            }
            if set.added.len() != rows || set.changed.len() != rows || set.dirty.len() != rows {
                return Err(format!("component {name}'s ticks do not match its rows"));
            }
            if set
                .changed
                .iter()
                .chain(&set.added)
                .any(|tick| *tick > self.tick)
            {
                return Err(format!("component {name} has a tick from the future"));
            }
            for (field, column) in set.columns.iter().enumerate() {
                let Column::Ref(targets) = column else {
                    continue;
                };
                for (row, target) in targets.iter().enumerate() {
                    let Some(target) = target else { continue };
                    let referrer = Referrer {
                        holder: set.rows.ids[row],
                        key: ComponentKey(index as u32),
                        field: field as u8,
                    };
                    if !self.referrers(*target).contains(&referrer) {
                        return Err(format!(
                            "instance {}'s {name}.{field} points at {target}, and the reverse \
                             index does not know it",
                            referrer.holder
                        ));
                    }
                }
            }
            if set.removed.windows(2).any(|pair| pair[0].1 > pair[1].1)
                || set
                    .removed
                    .first()
                    .is_some_and(|(_, tick)| *tick <= set.removed_floor)
            {
                return Err(format!("component {name}'s removal log is out of order"));
            }
        }
        let indexed: usize = self.referrers.values().map(Vec::len).sum();
        let held: usize = self
            .sets
            .iter()
            .flat_map(|set| &set.columns)
            .filter_map(Column::as_refs)
            .map(|targets| targets.iter().flatten().count())
            .sum();
        if indexed != held {
            return Err(format!(
                "the reverse index lists {indexed} references, and the rows hold {held}"
            ));
        }
        Ok(())
    }
}

fn unindex(
    referrers: &mut HashMap<InstanceId, Vec<Referrer>>,
    target: InstanceId,
    referrer: Referrer,
) {
    if let Some(list) = referrers.get_mut(&target) {
        if let Some(at) = list.iter().position(|entry| *entry == referrer) {
            list.swap_remove(at);
        }
        if list.is_empty() {
            referrers.remove(&target);
        }
    }
}

fn adopt(
    id: InstanceId,
    def: &ComponentDef,
    mut values: BTreeMap<String, FieldValue>,
    report: &mut MigrationReport,
) -> Vec<FieldValue> {
    let row = def
        .fields
        .iter()
        .map(|field| {
            let saved = values
                .remove(&field.name)
                .or_else(|| field.renamed_from.iter().find_map(|old| values.remove(old)));
            match saved {
                None => field.default.clone(),
                Some(value) => field.convert(&def.name, value).unwrap_or_else(|error| {
                    report.lose(id, Loss::Reset, || error.to_string());
                    field.default.clone()
                }),
            }
        })
        .collect();
    for gone in values.keys() {
        report.lose(id, Loss::Dropped, || {
            format!("{} has no field {gone}", def.name)
        });
    }
    row
}
