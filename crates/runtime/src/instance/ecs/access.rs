use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::value::RawValue;

use super::schema::{ComponentDef, ComponentError, ComponentKey, FieldType, FieldValue, OnDestroy};
use super::store::{ComponentStore, Incoming, MigrationReport, MissedRemovals, Referrer};
use crate::instance::{InstanceArena, InstanceEventKind, InstanceId};
use crate::phase;

fn write_allowed(component: &str) -> bool {
    if !phase::in_parallel() {
        return true;
    }
    phase::allow_datamodel_write(&format!("{component} (a component)"))
}

impl InstanceArena {
    pub fn components(&self) -> &ComponentStore {
        &self.components
    }

    pub fn take_component_migrations(
        &mut self,
        key: ComponentKey,
    ) -> Vec<super::store::PendingMigration> {
        self.components.take_pending_migrations(key)
    }

    pub fn component_key(&self, name: &str) -> Option<ComponentKey> {
        self.components.key(name)
    }

    pub fn define_component(
        &mut self,
        def: ComponentDef,
    ) -> Result<(ComponentKey, MigrationReport), ComponentError> {
        if !write_allowed(&def.name) {
            return Err(ComponentError::ParallelPhase {
                component: def.name.clone(),
            });
        }
        let nodes = &self.nodes;
        self.components.define(def, |slot| {
            let node = nodes[slot as usize]
                .as_ref()
                .expect("a component row is never left on a vacant slot");
            (node.id, node.class)
        })
    }

    pub fn undefine_component(&mut self, key: ComponentKey) -> Result<(), ComponentError> {
        if !write_allowed(self.components.name(key)) {
            return Err(ComponentError::ParallelPhase {
                component: self.components.name(key).to_owned(),
            });
        }
        self.components.undefine(key);
        Ok(())
    }

    fn definition_for_write(&self, key: ComponentKey) -> Result<Arc<ComponentDef>, ComponentError> {
        let name = self.components.name(key);
        let def =
            self.components
                .definition(key)
                .cloned()
                .ok_or_else(|| ComponentError::Undefined {
                    component: name.to_owned(),
                })?;
        if !write_allowed(name) {
            return Err(ComponentError::ParallelPhase {
                component: name.to_owned(),
            });
        }
        Ok(def)
    }

    fn live_slot(&self, id: InstanceId) -> Result<u32, ComponentError> {
        self.live(id).ok_or(ComponentError::Missing)?;
        Ok(self.slot_of(id).expect("a live instance has a slot") as u32)
    }

    #[doc(hidden)]
    pub fn readable_slot(&self, id: InstanceId) -> Option<u32> {
        let slot = self.slot_of(id)?;
        let node = self.nodes.get(slot)?.as_ref()?;
        (!node.destroyed || self.in_lifecycle_view(node)).then_some(slot as u32)
    }

    fn coerce_init(
        def: &ComponentDef,
        init: &[(&str, FieldValue)],
    ) -> Result<Vec<(usize, FieldValue)>, ComponentError> {
        init.iter()
            .map(|(name, value)| {
                let field = def
                    .field_index(name)
                    .ok_or_else(|| unknown_field(def, name))?;
                Ok((field, def.fields[field].coerce(&def.name, value.clone())?))
            })
            .collect()
    }

    pub fn add_component(
        &mut self,
        id: InstanceId,
        key: ComponentKey,
        init: &[(&str, FieldValue)],
    ) -> Result<bool, ComponentError> {
        let slot = self.live_slot(id)?;
        let def = self.definition_for_write(key)?;
        let missing = self.missing_requirements(id, slot, &def)?;
        self.check_addable(id, slot, key, &def)?;
        let init = Self::coerce_init(&def, init)?;
        for (field, value) in &init {
            self.check_ref(&def, *field, value)?;
        }
        for (required, required_def) in missing {
            let defaults = required_def
                .fields
                .iter()
                .map(|field| field.default.clone())
                .collect();
            self.push_row(id, slot, required, defaults);
        }
        Ok(self.add_checked(id, slot, key, &def, init))
    }

    pub(crate) fn add_component_alone(
        &mut self,
        id: InstanceId,
        key: ComponentKey,
        init: &[(&str, FieldValue)],
    ) -> Result<bool, ComponentError> {
        let slot = self.live_slot(id)?;
        let def = self.definition_for_write(key)?;
        self.check_addable(id, slot, key, &def)?;
        let init = Self::coerce_init(&def, init)?;
        Ok(self.add_checked(id, slot, key, &def, init))
    }

    fn check_addable(
        &self,
        id: InstanceId,
        slot: u32,
        key: ComponentKey,
        def: &ComponentDef,
    ) -> Result<(), ComponentError> {
        let node = self.node(id).expect("live");
        if !def.allows(node.class) {
            return Err(ComponentError::ClassNotAllowed {
                component: def.name.clone(),
                class: node.class.name().to_owned(),
                allowed: def.options.on.join(", "),
            });
        }
        if self.components.orphan_row(key, slot).is_some() {
            return Err(ComponentError::OrphanRow {
                component: def.name.clone(),
                instance: node.name.clone(),
            });
        }
        Ok(())
    }

    fn missing_requirements(
        &self,
        id: InstanceId,
        slot: u32,
        def: &ComponentDef,
    ) -> Result<Vec<(ComponentKey, Arc<ComponentDef>)>, ComponentError> {
        let mut order: Vec<(ComponentKey, Arc<ComponentDef>)> = Vec::new();
        let mut seen: Vec<String> = vec![def.name.clone()];
        self.visit_requirements(id, slot, def, &mut seen, &mut order)?;
        Ok(order)
    }

    fn visit_requirements(
        &self,
        id: InstanceId,
        slot: u32,
        def: &ComponentDef,
        seen: &mut Vec<String>,
        order: &mut Vec<(ComponentKey, Arc<ComponentDef>)>,
    ) -> Result<(), ComponentError> {
        for required in &def.options.requires {
            if seen.contains(required) {
                continue;
            }
            seen.push(required.clone());
            let requirement = |cause: ComponentError| ComponentError::Requirement {
                component: def.name.clone(),
                required: required.clone(),
                cause: Box::new(cause),
            };
            let key = self.components.key(required).ok_or_else(|| {
                requirement(ComponentError::Unknown {
                    name: required.clone(),
                })
            })?;
            let required_def = self.components.definition(key).cloned().ok_or_else(|| {
                requirement(ComponentError::Undefined {
                    component: required.clone(),
                })
            })?;
            if self.components.typed_row(key, slot).is_some() {
                continue;
            }
            self.check_addable(id, slot, key, &required_def)
                .map_err(requirement)?;
            self.visit_requirements(id, slot, &required_def, seen, order)?;
            order.push((key, required_def));
        }
        Ok(())
    }

    fn push_row(&mut self, id: InstanceId, slot: u32, key: ComponentKey, values: Vec<FieldValue>) {
        self.components.push_typed(key, slot, id, &values, None);
        if self.components.is_observed(key) {
            self.queue_event(id, InstanceEventKind::ComponentAdded(key));
        }
    }

    fn add_checked(
        &mut self,
        id: InstanceId,
        slot: u32,
        key: ComponentKey,
        def: &ComponentDef,
        init: Vec<(usize, FieldValue)>,
    ) -> bool {
        let observed = self.components.is_observed(key);
        if let Some(row) = self.components.typed_row(key, slot) {
            for (field, value) in &init {
                if self.components.set_field(key, row, *field, value) && observed {
                    self.queue_event(id, InstanceEventKind::ComponentChanged(key, *field as u8));
                }
            }
            return false;
        }
        let mut values: Vec<FieldValue> = def
            .fields
            .iter()
            .map(|field| field.default.clone())
            .collect();
        for (field, value) in init {
            values[field] = value;
        }
        self.push_row(id, slot, key, values);
        true
    }

    fn check_ref(
        &self,
        def: &ComponentDef,
        field: usize,
        value: &FieldValue,
    ) -> Result<(), ComponentError> {
        let (FieldValue::Ref(Some(target)), FieldType::Ref { class, .. }) =
            (value, &def.fields[field].ty)
        else {
            return Ok(());
        };
        let destroyed = || ComponentError::RefDestroyed {
            component: def.name.clone(),
            field: def.fields[field].name.clone(),
            target: format!("instance {target}"),
        };
        let Some(node) = self.get_including_destroyed(*target) else {
            return if self.issued_here(*target) {
                Err(destroyed())
            } else {
                Ok(())
            };
        };
        if node.destroyed {
            return Err(ComponentError::RefDestroyed {
                component: def.name.clone(),
                field: def.fields[field].name.clone(),
                target: node.name.clone(),
            });
        }
        if let Some(class) = class
            && !node.class.is_a(class)
        {
            return Err(ComponentError::RefClass {
                component: def.name.clone(),
                field: def.fields[field].name.clone(),
                class: class.clone(),
                target: node.name.clone(),
                target_class: node.class.name().to_owned(),
            });
        }
        Ok(())
    }

    #[doc(hidden)]
    pub fn check_component_ref(
        &self,
        key: ComponentKey,
        field: usize,
        value: &FieldValue,
    ) -> Result<(), ComponentError> {
        match self.components.definition(key) {
            Some(def) if field < def.fields.len() => self.check_ref(def, field, value),
            _ => Ok(()),
        }
    }

    pub fn remove_component(
        &mut self,
        id: InstanceId,
        key: ComponentKey,
    ) -> Result<bool, ComponentError> {
        let slot = self.live_slot(id)?;
        if self.components.typed_row(key, slot).is_some()
            && let Some(by) = self.required_by(slot, key).first()
        {
            return Err(ComponentError::RequiredBy {
                component: self.components.name(key).to_owned(),
                instance: self
                    .node(id)
                    .map(|node| node.name.clone())
                    .unwrap_or_default(),
                by: self.components.name(*by).to_owned(),
            });
        }
        self.remove_component_forced(id, key)
    }

    fn required_by(&self, slot: u32, key: ComponentKey) -> Vec<ComponentKey> {
        let name = self.components.name(key);
        let mut by: Vec<ComponentKey> = self
            .components
            .keys()
            .filter(|other| *other != key && self.components.typed_row(*other, slot).is_some())
            .filter(|other| {
                self.components
                    .definition(*other)
                    .is_some_and(|def| def.options.requires.iter().any(|required| required == name))
            })
            .collect();
        by.sort_by(|a, b| self.components.name(*a).cmp(self.components.name(*b)));
        by
    }

    pub(crate) fn remove_component_forced(
        &mut self,
        id: InstanceId,
        key: ComponentKey,
    ) -> Result<bool, ComponentError> {
        let slot = self.live_slot(id)?;
        if !write_allowed(self.components.name(key)) {
            return Err(ComponentError::ParallelPhase {
                component: self.components.name(key).to_owned(),
            });
        }
        let typed = self.components.remove_typed(key, slot);
        let orphan = self.components.remove_orphan(key, slot);
        if typed && self.components.is_observed(key) {
            self.queue_event(id, InstanceEventKind::ComponentRemoved(key));
        }
        Ok(typed || orphan)
    }

    fn remove_component_and_requirers(&mut self, id: InstanceId, key: ComponentKey) {
        let Some(slot) = self.live(id).and(self.slot_of(id)) else {
            return;
        };
        for by in self.required_by(slot as u32, key) {
            self.remove_component_and_requirers(id, by);
        }
        let _ = self.remove_component_forced(id, key);
    }

    pub fn referencing(
        &self,
        target: InstanceId,
        key: ComponentKey,
        field: Option<usize>,
    ) -> Vec<InstanceId> {
        let mut holders: Vec<InstanceId> = self
            .components
            .referrers(target)
            .iter()
            .filter(|referrer| {
                referrer.key == key
                    && field.is_none_or(|field| usize::from(referrer.field) == field)
            })
            .map(|referrer| referrer.holder)
            .filter(|holder| self.live(*holder).is_some())
            .collect();
        holders.sort_unstable();
        holders.dedup();
        holders
    }

    pub fn component_referrers(&self, target: InstanceId) -> Vec<(InstanceId, String)> {
        let mut found: Vec<(InstanceId, String)> = self
            .components
            .referrers(target)
            .iter()
            .filter(|referrer| self.live(referrer.holder).is_some())
            .filter_map(|referrer| {
                let definition = self.components.definition(referrer.key)?;
                let field = definition.fields.get(usize::from(referrer.field))?;
                Some((
                    referrer.holder,
                    format!("{}.{}", definition.name, field.name),
                ))
            })
            .collect();
        found.sort();
        found.dedup();
        found
    }

    pub(in crate::instance) fn apply_destroy_policies(&mut self, targets: &[InstanceId]) {
        if self.components.is_empty() {
            return;
        }
        let mut pending: Vec<(Referrer, OnDestroy)> = Vec::new();
        for target in targets {
            for referrer in self.components.referrers(*target) {
                if self.live(referrer.holder).is_none() {
                    continue;
                }
                let Some(FieldType::Ref { on_destroy, .. }) = self
                    .components
                    .definition(referrer.key)
                    .and_then(|def| def.fields.get(usize::from(referrer.field)))
                    .map(|field| &field.ty)
                else {
                    continue;
                };
                pending.push((*referrer, *on_destroy));
            }
        }
        pending.sort_unstable_by_key(|(referrer, policy)| (*policy as u8, *referrer));
        for (referrer, policy) in pending {
            if self.live(referrer.holder).is_none() {
                continue;
            }
            match policy {
                OnDestroy::Clear => {
                    let Some(slot) = self.slot_of(referrer.holder) else {
                        continue;
                    };
                    let Some(row) = self.components.typed_row(referrer.key, slot as u32) else {
                        continue;
                    };
                    let field = usize::from(referrer.field);
                    if self
                        .components
                        .set_field(referrer.key, row, field, &FieldValue::Ref(None))
                        && self.components.is_observed(referrer.key)
                    {
                        self.queue_event(
                            referrer.holder,
                            InstanceEventKind::ComponentChanged(referrer.key, referrer.field),
                        );
                    }
                }
                OnDestroy::Remove => {
                    self.remove_component_and_requirers(referrer.holder, referrer.key);
                }
                OnDestroy::Destroy => {
                    let _ = self.destroy(referrer.holder);
                }
            }
        }
    }

    pub fn has_component(&self, id: InstanceId, key: ComponentKey) -> bool {
        self.readable_slot(id)
            .is_some_and(|slot| self.components.typed_row(key, slot).is_some())
    }

    pub fn component_value(
        &self,
        id: InstanceId,
        key: ComponentKey,
        field: usize,
    ) -> Option<FieldValue> {
        let slot = self.readable_slot(id)?;
        let row = self.components.typed_row(key, slot)?;
        (field < self.components.definition(key)?.fields.len())
            .then(|| self.components.value(key, row, field))
    }

    pub fn component_values(&self, id: InstanceId, key: ComponentKey) -> Option<Vec<FieldValue>> {
        let slot = self.readable_slot(id)?;
        let row = self.components.typed_row(key, slot)?;
        let fields = self.components.definition(key)?.fields.len();
        Some(
            (0..fields)
                .map(|field| self.components.value(key, row, field))
                .collect(),
        )
    }

    pub fn set_component_field(
        &mut self,
        id: InstanceId,
        key: ComponentKey,
        field: usize,
        value: FieldValue,
    ) -> Result<bool, ComponentError> {
        let slot = self.live_slot(id)?;
        let def = self.definition_for_write(key)?;
        let Some(row) = self.components.typed_row(key, slot) else {
            return Err(ComponentError::NotPresent {
                component: def.name.clone(),
                instance: self
                    .node(id)
                    .map(|node| node.name.clone())
                    .unwrap_or_default(),
            });
        };
        let Some(field_def) = def.fields.get(field) else {
            return Err(unknown_field(&def, &format!("#{field}")));
        };
        let value = field_def.coerce(&def.name, value)?;
        self.check_ref(&def, field, &value)?;
        let changed = self.components.set_field(key, row, field, &value);
        if changed && self.components.is_observed(key) {
            self.queue_event(id, InstanceEventKind::ComponentChanged(key, field as u8));
        }
        Ok(changed)
    }

    #[doc(hidden)]
    pub fn set_checked_component_field(
        &mut self,
        id: InstanceId,
        key: ComponentKey,
        field: usize,
        value: &FieldValue,
    ) -> Result<bool, ComponentError> {
        let slot = self.live_slot(id)?;
        if !write_allowed(self.components.name(key)) {
            return Err(ComponentError::ParallelPhase {
                component: self.components.name(key).to_owned(),
            });
        }
        let Some(row) = self.components.typed_row(key, slot) else {
            return Err(ComponentError::NotPresent {
                component: self.components.name(key).to_owned(),
                instance: self
                    .node(id)
                    .map(|node| node.name.clone())
                    .unwrap_or_default(),
            });
        };
        if let FieldValue::Ref(Some(_)) = value {
            self.check_component_ref(key, field, value)?;
        }
        let changed = self.components.set_field(key, row, field, value);
        if changed && self.components.is_observed(key) {
            self.queue_event(id, InstanceEventKind::ComponentChanged(key, field as u8));
        }
        Ok(changed)
    }

    #[doc(hidden)]
    pub fn apply_recorded_component_write(
        &mut self,
        id: InstanceId,
        key: ComponentKey,
        row: u32,
        field: usize,
        value: &FieldValue,
    ) -> Result<bool, ComponentError> {
        if key.index() >= self.components.key_count()
            || self.components.row_ids(key).get(row as usize) != Some(&id)
            || self.live(id).is_none()
        {
            return self.set_checked_component_field(id, key, field, value);
        }
        let changed = self.components.set_field(key, row as usize, field, value);
        if changed && self.components.is_observed(key) {
            self.queue_event(id, InstanceEventKind::ComponentChanged(key, field as u8));
        }
        Ok(changed)
    }

    pub fn observe_component(&mut self, key: ComponentKey) {
        self.components.observe(key);
    }

    pub fn set_component_field_named(
        &mut self,
        id: InstanceId,
        key: ComponentKey,
        field: &str,
        value: FieldValue,
    ) -> Result<bool, ComponentError> {
        let def =
            self.components
                .definition(key)
                .cloned()
                .ok_or_else(|| ComponentError::Undefined {
                    component: self.components.name(key).to_owned(),
                })?;
        let index = def
            .field_index(field)
            .ok_or_else(|| unknown_field(&def, field))?;
        self.set_component_field(id, key, index, value)
    }

    pub fn component_keys_of(&self, id: InstanceId) -> Vec<ComponentKey> {
        let Some(slot) = self.readable_slot(id) else {
            return Vec::new();
        };
        let mut keys: Vec<ComponentKey> = self
            .components
            .keys()
            .filter(|key| self.components.typed_row(*key, slot).is_some())
            .collect();
        keys.sort_by(|a, b| self.components.name(*a).cmp(self.components.name(*b)));
        keys
    }

    pub fn component_instances(&self, key: ComponentKey) -> Vec<InstanceId> {
        if key.index() >= self.components.key_count() {
            return Vec::new();
        }
        let mut ids: Vec<InstanceId> = self
            .components
            .row_ids(key)
            .iter()
            .copied()
            .filter(|id| self.live(*id).is_some())
            .collect();
        ids.sort_unstable();
        ids
    }

    pub fn orphan_components_of(&self, id: InstanceId) -> Vec<String> {
        let Some(slot) = self.readable_slot(id) else {
            return Vec::new();
        };
        let mut names: Vec<String> = self
            .components
            .keys()
            .filter(|key| self.components.orphan_row(*key, slot).is_some())
            .map(|key| self.components.name(key).to_owned())
            .collect();
        names.sort();
        names
    }

    pub fn orphan_component_json(&self, id: InstanceId, key: ComponentKey) -> Option<&str> {
        let slot = self.readable_slot(id)?;
        let row = self.components.orphan_row(key, slot)?;
        Some(self.components.raw(key, row).get())
    }

    pub fn component_ticks(&self, id: InstanceId, key: ComponentKey) -> Option<(u64, u64)> {
        let slot = self.readable_slot(id)?;
        let row = self.components.typed_row(key, slot)?;
        Some(self.components.row_ticks(key, row))
    }

    pub fn components_removed_since(
        &self,
        key: ComponentKey,
        since: u64,
    ) -> Result<Vec<InstanceId>, MissedRemovals> {
        self.components.removed_since(key, since)
    }

    pub fn take_component_dirty(&mut self, key: ComponentKey) -> Vec<(InstanceId, u64)> {
        let nodes = &self.nodes;
        self.components.take_dirty(key, |slot| {
            nodes[slot as usize]
                .as_ref()
                .is_some_and(|node| !node.destroyed)
        })
    }

    pub fn components_alike(&self, other: &InstanceArena) -> bool {
        self.components_alike_where(other, |_| true)
    }

    pub fn components_alike_where(
        &self,
        other: &InstanceArena,
        within: impl Fn(InstanceId) -> bool,
    ) -> bool {
        if self.components.is_empty() && other.components.is_empty() {
            return true;
        }
        let Some(holders) = self.components.differing_holders(&other.components) else {
            return true;
        };
        holders.into_iter().filter(|id| within(*id)).all(|id| {
            let (mine, theirs) = (self.component_wire(id), other.component_wire(id));
            mine.len() == theirs.len()
                && mine
                    .iter()
                    .zip(&theirs)
                    .all(|((name, value), (other_name, other_value))| {
                        name == other_name && value.get() == other_value.get()
                    })
        })
    }

    pub(crate) fn component_wire(&self, id: InstanceId) -> BTreeMap<String, Box<RawValue>> {
        if self.components.is_empty() {
            return BTreeMap::new();
        }
        match self.slot_of(id) {
            Some(slot) => self.components.wire_at(slot as u32),
            None => BTreeMap::new(),
        }
    }

    pub(crate) fn load_component_wire(
        &mut self,
        id: InstanceId,
        rows: &BTreeMap<String, Box<RawValue>>,
    ) -> MigrationReport {
        let mut report = MigrationReport::default();
        let Some(slot) = self.slot_of(id) else {
            return report;
        };
        let class = self.node(id).expect("slotted").class;
        for (name, raw) in rows {
            self.components.insert_incoming(
                slot as u32,
                id,
                class,
                name,
                Incoming::Raw(raw.clone()),
                &mut report,
            );
        }
        report
    }

    pub fn replace_components(
        &mut self,
        to: InstanceId,
        from: InstanceId,
    ) -> Result<(), ComponentError> {
        let slot = self.live_slot(to)?;
        let from = self.readable_slot(from).ok_or(ComponentError::Missing)?;
        if self.components.is_empty() {
            return Ok(());
        }
        if !write_allowed("the components of a rebuilt instance") {
            return Err(ComponentError::ParallelPhase {
                component: "every component".into(),
            });
        }
        let class = self.node(to).expect("live").class;
        self.components.replace_rows(from, slot, to, class);
        Ok(())
    }

    pub(in crate::instance) fn copy_components(&mut self, from: InstanceId, to: InstanceId) {
        if self.components.is_empty() {
            return;
        }
        let (Some(from), Some(slot)) = (self.slot_of(from), self.slot_of(to)) else {
            return;
        };
        self.components.copy_within(from as u32, slot as u32, to);
    }

    pub(in crate::instance) fn graft_components(
        &mut self,
        source: &InstanceArena,
        from: InstanceId,
        to: InstanceId,
    ) {
        if source.components.is_empty() {
            return;
        }
        let (Some(from), Some(slot)) = (source.slot_of(from), self.slot_of(to)) else {
            return;
        };
        let class = self.node(to).expect("slotted").class;
        let mut report = MigrationReport::default();
        for (name, incoming) in source.components.incoming_at(from as u32) {
            self.components
                .insert_incoming(slot as u32, to, class, &name, incoming, &mut report);
        }
    }
}

fn unknown_field(def: &ComponentDef, field: &str) -> ComponentError {
    ComponentError::UnknownField {
        component: def.name.clone(),
        field: field.to_owned(),
        fields: def
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
    }
}
