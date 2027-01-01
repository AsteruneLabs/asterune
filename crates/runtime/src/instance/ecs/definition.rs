use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use super::schema::{ComponentDef, ComponentOptions, FieldDef};
use super::store::{Loss, LostValue, MigrationReport};
use crate::instance::{ComponentClass, InstanceArena, InstanceComponent, InstanceId};

#[derive(Clone, Debug, PartialEq)]
pub struct Schema {
    pub fields: Vec<FieldDef>,
    pub options: ComponentOptions,
}

impl Schema {
    pub fn named(&self, name: &str) -> ComponentDef {
        ComponentDef {
            name: name.to_owned(),
            fields: self.fields.clone(),
            options: self.options.clone(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DefinitionError(pub String);

impl std::fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DefinitionError {}

#[doc(hidden)]
pub struct SchemaEvaluator(pub fn(&str) -> Result<Schema, String>);

inventory::collect!(SchemaEvaluator);

const CACHE_LIMIT: usize = 1024;

type Evaluated = Result<Arc<Schema>, DefinitionError>;

fn cache() -> &'static Mutex<HashMap<u64, Evaluated>> {
    static CACHE: std::sync::OnceLock<Mutex<HashMap<u64, Evaluated>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn source_hash(source: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

pub fn evaluate_with(source: &str, cooked: Option<&str>) -> Result<Arc<Schema>, DefinitionError> {
    if let Some(found) =
        cooked.and_then(|text| super::cooked::read(text, &super::cooked::source_hash(source)))
    {
        return found;
    }
    evaluate(source)
}

pub fn cook(source: &str, cooked: Option<&str>) -> Option<String> {
    let hash = super::cooked::source_hash(source);
    if let Some(text) = cooked
        && super::cooked::read(text, &hash).is_some()
    {
        return Some(text.to_owned());
    }
    evaluate(source)
        .ok()
        .map(|schema| super::cooked::cook(&schema, &hash))
}

fn can_evaluate() -> bool {
    inventory::iter::<SchemaEvaluator>
        .into_iter()
        .next()
        .is_some()
}

pub fn evaluate(source: &str) -> Result<Arc<Schema>, DefinitionError> {
    let hash = source_hash(source);
    if let Some(found) = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&hash)
    {
        return found.clone();
    }
    let result = match inventory::iter::<SchemaEvaluator>.into_iter().next() {
        Some(evaluate) => (evaluate.0)(source).map(Arc::new).map_err(DefinitionError),
        None => Err(DefinitionError(
            "this component definition's schema was not cooked from its source: save the place \
             with a current Studio (or add the astra module)"
                .to_owned(),
        )),
    };
    let mut cache = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(hash, result.clone());
    result
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DefinitionStatus {
    Defined,
    Error(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DefinitionMessage {
    pub definition: InstanceId,
    pub error: bool,
    pub text: String,
    pub lost: Vec<LostValue>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Registry {
    seen: Option<(u64, u64)>,
    hashed: HashMap<InstanceId, (u64, u64)>,
    fingerprint: Vec<(InstanceId, String, u64)>,
    status: BTreeMap<InstanceId, DefinitionStatus>,
    defines: BTreeMap<String, InstanceId>,
    entity_defs: BTreeMap<String, Arc<ComponentDef>>,
    entity_revision: u64,
}

impl Registry {
    pub(crate) fn status(&self, definition: InstanceId) -> Option<&DefinitionStatus> {
        self.status.get(&definition)
    }

    pub(crate) fn defined_by(&self, name: &str) -> Option<InstanceId> {
        self.defines.get(name).copied()
    }
}

impl InstanceArena {
    pub fn entity_component_definitions(&self) -> &BTreeMap<String, Arc<ComponentDef>> {
        &self.components.registry.entity_defs
    }

    pub fn entity_definitions_revision(&self) -> u64 {
        self.components.registry.entity_revision
    }
}

impl InstanceArena {
    pub fn sync_component_definitions(&mut self) -> Vec<DefinitionMessage> {
        let signature = (
            self.topology_revision(),
            self.class_revision(ComponentClass::Definition),
        );
        let mut registry = std::mem::take(&mut self.components.registry);
        if registry.seen == Some(signature) {
            self.components.registry = registry;
            return Vec::new();
        }
        registry.seen = Some(signature);
        let ids = self.component_ids(ComponentClass::Definition);
        let mut fingerprint = Vec::with_capacity(ids.len());
        let mut sources: HashMap<InstanceId, (String, Option<String>)> = HashMap::new();
        for &id in ids.iter() {
            let Some(node) = self.live(id) else { continue };
            let InstanceComponent::Script(script) = &node.component else {
                continue;
            };
            let hash = match registry.hashed.get(&id) {
                Some((revision, hash)) if *revision == node.mutation_revision() => *hash,
                _ => {
                    let hash = source_hash(&script.source);
                    registry.hashed.insert(id, (node.mutation_revision(), hash));
                    hash
                }
            };
            fingerprint.push((id, node.name.clone(), hash));
            sources.insert(id, (script.source.clone(), script.cooked.clone()));
        }
        registry.hashed.retain(|id, _| sources.contains_key(id));
        if fingerprint == registry.fingerprint {
            self.components.registry = registry;
            return Vec::new();
        }
        registry.fingerprint = fingerprint.clone();

        let mut by_name: BTreeMap<String, Vec<InstanceId>> = BTreeMap::new();
        for (id, name, _) in &fingerprint {
            by_name.entry(name.clone()).or_default().push(*id);
        }
        let named: HashMap<InstanceId, &str> = fingerprint
            .iter()
            .map(|(id, name, _)| (*id, name.as_str()))
            .collect();
        for (old, id) in &registry.defines {
            let Some(&new) = named.get(id) else { continue };
            if new == old
                || by_name.get(new).is_none_or(|ids| ids.len() != 1)
                || by_name.contains_key(old.as_str())
            {
                continue;
            }
            if let Some(key) = self.components.key(old)
                && self.components.key(new).is_none()
            {
                self.components.rename(key, new);
            }
        }
        let mut status: BTreeMap<InstanceId, DefinitionStatus> = BTreeMap::new();
        let mut defines: BTreeMap<String, InstanceId> = BTreeMap::new();
        let mut messages = Vec::new();
        let mut reports: Vec<(InstanceId, String, MigrationReport)> = Vec::new();
        let mut evaluated: BTreeMap<String, (InstanceId, ComponentDef)> = BTreeMap::new();
        for (name, definitions) in &by_name {
            if definitions.len() > 1 {
                let paths: Vec<String> = definitions.iter().map(|id| self.path_of(*id)).collect();
                let text = format!(
                    "{} ComponentDefinitions are named {name}: {}. A component's name is its \
                     definition's, and names are global in a place, so neither is used. Rename \
                     one of them",
                    definitions.len(),
                    list(&paths)
                );
                for id in definitions {
                    status.insert(*id, DefinitionStatus::Error(text.clone()));
                }
                continue;
            }
            let id = definitions[0];
            let (source, cooked) = &sources[&id];
            let outcome = evaluate_with(source, cooked.as_deref())
                .map_err(|error| error.0)
                .and_then(|schema| {
                    let def = schema.named(name);
                    if def.options.world == super::ComponentWorld::Entities {
                        crate::entities::script::entity_fields(&def)?;
                    } else {
                        def.validate().map_err(|error| error.to_string())?;
                    }
                    Ok(def)
                });
            match outcome {
                Ok(def) => {
                    evaluated.insert(name.clone(), (id, def));
                }
                Err(_)
                    if !can_evaluate()
                        && self
                            .components
                            .key(name)
                            .is_some_and(|key| self.components.definition(key).is_some()) =>
                {
                    status.insert(id, DefinitionStatus::Defined);
                }
                Err(text) => {
                    status.insert(id, DefinitionStatus::Error(text));
                }
            }
        }
        for (name, text) in requirement_errors(&evaluated, &by_name) {
            let (id, _) = evaluated.remove(&name).expect("judged from this set");
            status.insert(id, DefinitionStatus::Error(text));
        }
        let mut gained_requires: Vec<(InstanceId, String)> = Vec::new();
        let mut entity_defs: BTreeMap<String, Arc<ComponentDef>> = BTreeMap::new();
        for (name, (id, def)) in evaluated {
            if def.options.world == super::ComponentWorld::Entities {
                if let Some(key) = self.components.key(&name)
                    && self.components.definition(key).is_some()
                {
                    let _ = self.undefine_component(key);
                }
                let def = match registry.entity_defs.get(&name) {
                    Some(known) if **known == def => Arc::clone(known),
                    _ => Arc::new(def),
                };
                entity_defs.insert(name.clone(), def);
                status.insert(id, DefinitionStatus::Defined);
                defines.insert(name, id);
                continue;
            }
            let current = self
                .components
                .key(&name)
                .and_then(|key| self.components.definition(key));
            if current.map(|current| **current != def).unwrap_or(true) {
                let requires = !def.options.requires.is_empty();
                match self.define_component(def) {
                    Ok((_, report)) => {
                        reports.push((id, name.clone(), report));
                        if requires {
                            gained_requires.push((id, name.clone()));
                        }
                    }
                    Err(error) => {
                        status.insert(id, DefinitionStatus::Error(error.to_string()));
                        continue;
                    }
                }
            }
            status.insert(id, DefinitionStatus::Defined);
            defines.insert(name, id);
        }
        if entity_defs != registry.entity_defs {
            registry.entity_defs = entity_defs;
            registry.entity_revision += 1;
        }
        for name in registry.defines.keys() {
            if !defines.contains_key(name)
                && let Some(key) = self.components.key(name)
                && self.components.definition(key).is_some()
            {
                let _ = self.undefine_component(key);
            }
        }
        for (id, next) in &status {
            if registry.status.get(id) == Some(next) {
                continue;
            }
            if let DefinitionStatus::Error(text) = next {
                messages.push(DefinitionMessage {
                    definition: *id,
                    error: true,
                    text: format!("{}: {text}", self.path_of(*id)),
                    lost: Vec::new(),
                });
            }
        }
        for (id, name, report) in reports {
            if let Some(text) = self.migration_text(&name, &report) {
                messages.push(DefinitionMessage {
                    definition: id,
                    error: false,
                    text: format!("{}: {text}", self.path_of(id)),
                    lost: report.lost,
                });
            }
        }
        for (id, name) in gained_requires {
            if let Some(text) = self.fill_requirements(&name) {
                messages.push(DefinitionMessage {
                    definition: id,
                    error: false,
                    text: format!("{}: {text}", self.path_of(id)),
                    lost: Vec::new(),
                });
            }
        }
        registry.status = status;
        registry.defines = defines;
        self.components.registry = registry;
        messages
    }

    pub fn definition_status(&self, definition: InstanceId) -> Option<&DefinitionStatus> {
        self.components.registry.status(definition)
    }

    pub fn definition_of(&self, component: &str) -> Option<InstanceId> {
        self.components.registry.defined_by(component)
    }

    fn fill_requirements(&mut self, name: &str) -> Option<String> {
        let key = self.components.key(name)?;
        let def = self.components.definition(key)?.clone();
        let mut gained = 0usize;
        let mut refused: Option<String> = None;
        let mut refused_count = 0usize;
        for holder in self.component_instances(key) {
            let before = self.component_keys_of(holder).len();
            match self.add_component(holder, key, &[]) {
                Ok(_) => {
                    if self.component_keys_of(holder).len() > before {
                        gained += 1;
                    }
                }
                Err(error) => {
                    refused_count += 1;
                    refused.get_or_insert_with(|| error.to_string());
                }
            }
        }
        let required = list(&def.options.requires);
        let mut parts = Vec::new();
        if gained > 0 {
            parts.push(format!(
                "{gained} instance{} carrying {name} gained {required}, which {name} requires",
                plural(gained)
            ));
        }
        if let Some(reason) = refused {
            parts.push(format!(
                "{refused_count} instance{} carrying {name} could not be given {required}: {reason}",
                plural(refused_count)
            ));
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }

    fn path_of(&self, id: InstanceId) -> String {
        self.full_name(id)
            .unwrap_or_else(|| format!("instance {id}"))
    }

    fn migration_text(&self, name: &str, report: &MigrationReport) -> Option<String> {
        let mut parts = Vec::new();
        let which = |loss: Loss, count: usize| {
            const NAMED: usize = 3;
            let mut named: Vec<String> = report
                .lost
                .iter()
                .filter(|value| value.loss == loss)
                .take(NAMED)
                .map(|value| format!("{}: {}", self.path_of(value.id), value.reason))
                .collect();
            if count > named.len() {
                named.push(format!("and {} more", count - named.len()));
            }
            named.join("; ")
        };
        let count = report.dropped_fields;
        if count > 0 {
            parts.push(format!(
                "{count} saved value{} of fields that {name} no longer declares will be dropped \
                 on the next save ({})",
                plural(count),
                which(Loss::Dropped, count)
            ));
        }
        let count = report.reset_fields;
        if count > 0 {
            parts.push(format!(
                "{count} value{} could not be converted to the field's new type and {} reset to \
                 the default ({})",
                plural(count),
                if count == 1 { "was" } else { "were" },
                which(Loss::Reset, count)
            ));
        }
        let count = report.disallowed;
        if count > 0 {
            parts.push(format!(
                "{count} instance{} carry saved {name} values on a class its `on` option does \
                 not allow; they are kept as saved ({})",
                plural(count),
                which(Loss::Disallowed, count)
            ));
        }
        let count = report.unreadable;
        if count > 0 {
            parts.push(format!(
                "{count} saved {name} value{} could not be read and {} kept as saved ({})",
                plural(count),
                if count == 1 { "is" } else { "are" },
                which(Loss::Unreadable, count)
            ));
        }
        (!parts.is_empty()).then(|| parts.join(". "))
    }
}

fn requirement_errors(
    evaluated: &BTreeMap<String, (InstanceId, ComponentDef)>,
    by_name: &BTreeMap<String, Vec<InstanceId>>,
) -> BTreeMap<String, String> {
    let mut refused: BTreeMap<String, String> = BTreeMap::new();
    for name in evaluated.keys() {
        if refused.contains_key(name) {
            continue;
        }
        if let Some(cycle) = cycle_from(evaluated, name) {
            let text = format!(
                "its `requires` goes round in a cycle: {}. A component cannot require itself, \
                 even through others. Take one of them out of the chain",
                cycle.join(" → ")
            );
            for member in &cycle[..cycle.len() - 1] {
                refused
                    .entry(member.clone())
                    .or_insert_with(|| text.clone());
            }
        }
    }
    loop {
        let mut more = Vec::new();
        for (name, (_, def)) in evaluated {
            if refused.contains_key(name) {
                continue;
            }
            for required in &def.options.requires {
                let text = if refused.contains_key(required) {
                    format!(
                        "it requires {required}, whose definition defines nothing (see its own \
                         error). Fix {required} first"
                    )
                } else if evaluated.contains_key(required) {
                    continue;
                } else if by_name.contains_key(required) {
                    format!(
                        "it requires {required}, whose definition defines nothing (see its own \
                         error). Fix {required} first"
                    )
                } else {
                    format!(
                        "it requires {required}, and no ComponentDefinition in this place is \
                         named {required}. Define {required}, or take it out of `requires`"
                    )
                };
                more.push((name.clone(), text));
                break;
            }
        }
        if more.is_empty() {
            return refused;
        }
        refused.extend(more);
    }
}

fn cycle_from(
    evaluated: &BTreeMap<String, (InstanceId, ComponentDef)>,
    start: &str,
) -> Option<Vec<String>> {
    fn visit(
        evaluated: &BTreeMap<String, (InstanceId, ComponentDef)>,
        start: &str,
        at: &str,
        path: &mut Vec<String>,
        seen: &mut std::collections::BTreeSet<String>,
    ) -> bool {
        let Some((_, def)) = evaluated.get(at) else {
            return false;
        };
        for required in &def.options.requires {
            if required == start {
                path.push(required.clone());
                return true;
            }
            if !seen.insert(required.clone()) {
                continue;
            }
            path.push(required.clone());
            if visit(evaluated, start, required, path, seen) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = vec![start.to_owned()];
    let mut seen = std::collections::BTreeSet::new();
    visit(evaluated, start, start, &mut path, &mut seen).then_some(path)
}

fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}
