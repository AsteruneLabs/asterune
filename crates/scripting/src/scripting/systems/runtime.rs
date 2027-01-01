use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::define::LuaSystemDefinition;
use super::order::{self, Said, Schedule};
use super::tracking::Tracking;
use crate::instance::ecs::ComponentKey;
use crate::instance::{InstanceArena, InstanceId};
use crate::scripting::components::recorded::{WriteConflict, Writer};
use crate::scripting::signals::VmFunction;
use crate::system_phase::SystemPhase;

const ERROR_BUDGET: usize = 16;

const CONFLICT_BUDGET: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Target {
    System(InstanceId),
    Set(String),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SystemStats {
    pub(crate) last_ms: f64,
    pub(crate) average_ms: f64,
    pub(crate) runs: u64,
    pub(crate) rows: u64,
    pub(crate) reads: BTreeSet<String>,
    pub(crate) writes: BTreeSet<String>,
    pub(crate) errors: Vec<(String, u64)>,
    pub(crate) errors_dropped: u64,
}

pub(crate) struct SystemEntry {
    pub(crate) id: InstanceId,
    pub(crate) run: VmFunction,
    pub(crate) phase: SystemPhase,
    pub(crate) after: Vec<Target>,
    pub(crate) before: Vec<Target>,
    pub(crate) sets: Vec<String>,
    pub(crate) interval: f64,
    pub(crate) server: bool,
    pub(crate) group: Option<InstanceId>,
    accumulated: f64,
    pub(crate) stats: SystemStats,
}

impl SystemEntry {
    pub(crate) fn new(
        id: InstanceId,
        run: VmFunction,
        definition: LuaSystemDefinition,
        server: bool,
        group: Option<InstanceId>,
    ) -> Self {
        Self {
            id,
            run,
            phase: definition.phase,
            after: definition.after,
            before: definition.before,
            sets: definition.sets,
            interval: definition.interval,
            server,
            group,
            accumulated: 0.0,
            stats: SystemStats::default(),
        }
    }
}

pub(crate) struct Due {
    pub(crate) id: InstanceId,
    pub(crate) run: VmFunction,
    pub(crate) dt: f64,
    pub(crate) position: u32,
    pub(crate) group: Option<InstanceId>,
}

pub(crate) struct SystemRun {
    pub(crate) id: InstanceId,
    pub(crate) ms: f64,
    pub(crate) tracking: Tracking,
    pub(crate) error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ConflictRecord {
    pub(crate) phase: SystemPhase,
    pub(crate) writers: Vec<String>,
    pub(crate) component: String,
    pub(crate) field: String,
    pub(crate) instance: String,
    pub(crate) frames: u64,
}

#[derive(Default)]
pub(crate) struct SystemRuntime {
    entries: BTreeMap<InstanceId, SystemEntry>,
    generation: u64,
    built: Option<(u64, u64, u64)>,
    pub(crate) schedule: Schedule,
    said: HashSet<String>,
    pub(crate) conflicts: Vec<ConflictRecord>,
    conflicts_dropped: u64,
    frame: u64,
}

impl SystemRuntime {
    pub(crate) fn register(&mut self, entry: SystemEntry) {
        self.entries.insert(entry.id, entry);
        self.generation += 1;
    }

    pub(crate) fn remove(&mut self, id: InstanceId) -> bool {
        let removed = self.entries.remove(&id).is_some();
        if removed {
            self.generation += 1;
        }
        removed
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn has_fixed(&self) -> bool {
        self.entries.values().any(|entry| {
            matches!(
                entry.phase,
                SystemPhase::PhysicsStep | SystemPhase::AfterPhysicsStep
            )
        })
    }

    pub(crate) fn entry(&self, id: InstanceId) -> Option<&SystemEntry> {
        self.entries.get(&id)
    }

    pub(crate) fn needs_build(&self, topology: u64, eligibility: u64) -> bool {
        self.built != Some((topology, eligibility, self.generation))
    }

    pub(crate) fn build(
        &mut self,
        arena: &InstanceArena,
        topology: u64,
        eligibility: u64,
        runs: impl Fn(&SystemEntry) -> Result<(), String>,
    ) -> Vec<(bool, String)> {
        let (schedule, said) = order::build(&self.entries, arena, runs);
        self.schedule = schedule;
        self.built = Some((topology, eligibility, self.generation));
        self.fresh(said)
    }

    fn fresh(&mut self, said: Vec<Said>) -> Vec<(bool, String)> {
        said.into_iter()
            .filter(|message| self.said.insert(message.text.clone()))
            .map(|message| (message.error, message.text))
            .collect()
    }

    pub(crate) fn due(
        &mut self,
        phase: SystemPhase,
        dt: f64,
        allowed: impl Fn(&SystemEntry) -> Result<(), String>,
    ) -> (Vec<Due>, Vec<(bool, String)>) {
        let mut due = Vec::new();
        let mut refused = Vec::new();
        for (position, id) in self.schedule.phases[phase.index()].iter().enumerate() {
            let Some(entry) = self.entries.get_mut(id) else {
                continue;
            };
            entry.accumulated += dt;
            if entry.interval > 0.0 && entry.accumulated < entry.interval {
                continue;
            }
            if let Err(reason) = allowed(entry) {
                refused.push(Said {
                    error: true,
                    text: reason,
                });
                continue;
            }
            due.push(Due {
                id: *id,
                run: entry.run.clone(),
                dt: std::mem::take(&mut entry.accumulated),
                position: position as u32,
                group: entry.group,
            });
        }
        (due, self.fresh(refused))
    }

    pub(crate) fn finish(
        &mut self,
        phase: SystemPhase,
        runs: Vec<SystemRun>,
        arena: &InstanceArena,
    ) -> Vec<(bool, String)> {
        let mut messages = Vec::new();
        self.frame += 1;
        let store = arena.components();
        let component_name = |key: ComponentKey| -> String {
            if key.index() < store.key_count() {
                store.name(key).to_owned()
            } else {
                "a component".to_owned()
            }
        };
        let field_name = |key: ComponentKey, field: u8| -> String {
            store
                .definition(key)
                .and_then(|def| def.fields.get(usize::from(field)))
                .map(|field| field.name.clone())
                .unwrap_or_else(|| format!("#{field}"))
        };
        let path = |id: InstanceId| {
            arena
                .full_name(id)
                .unwrap_or_else(|| "a destroyed System".to_owned())
        };
        if phase != SystemPhase::Parallel {
            for (at, first) in runs.iter().enumerate() {
                for second in &runs[at + 1..] {
                    if self.schedule.ordered(phase, first.id, second.id) {
                        continue;
                    }
                    if let Some((id, key, field)) = shared_write(&first.tracking, &second.tracking)
                    {
                        let record = ConflictRecord {
                            phase,
                            writers: vec![path(first.id), path(second.id)],
                            component: component_name(key),
                            field: field_name(key, field),
                            instance: path(id),
                            frames: 1,
                        };
                        if let Some(text) = self.note_conflict(record) {
                            messages.push((false, text));
                        }
                    }
                }
            }
        }
        for run in runs {
            let Some(entry) = self.entries.get_mut(&run.id) else {
                continue;
            };
            let stats = &mut entry.stats;
            stats.last_ms = run.ms;
            stats.average_ms = if stats.runs == 0 {
                run.ms
            } else {
                stats.average_ms * 0.9 + run.ms * 0.1
            };
            stats.runs += 1;
            stats.rows = run.tracking.rows;
            for key in &run.tracking.reads {
                stats.reads.insert(component_name(*key));
            }
            for (key, mask) in &run.tracking.writes {
                for field in 0..64u8 {
                    if mask & (1u64 << field) != 0 {
                        stats.writes.insert(format!(
                            "{}.{}",
                            component_name(*key),
                            field_name(*key, field)
                        ));
                    }
                }
            }
            if let Some(error) = run.error {
                let text = format!("System {} failed: {error}", path(run.id));
                match stats.errors.iter().position(|(seen, _)| *seen == text) {
                    Some(known) => stats.errors[known].1 += 1,
                    None if stats.errors.len() < ERROR_BUDGET => {
                        stats.errors.push((text.clone(), 1));
                        messages.push((true, text));
                    }
                    None => stats.errors_dropped += 1,
                }
            }
        }
        messages
    }

    pub(crate) fn finish_parallel_conflicts(
        &mut self,
        conflicts: &[WriteConflict],
        arena: &InstanceArena,
        writer_name: impl Fn(Writer) -> Option<(String, Option<InstanceId>)>,
    ) -> Vec<(bool, String)> {
        let mut messages = Vec::new();
        let store = arena.components();
        for conflict in conflicts {
            let writers: Vec<(String, Option<InstanceId>)> = conflict
                .writers
                .iter()
                .filter_map(|writer| writer_name(*writer))
                .collect();
            let ordered = writers.len() == 2
                && match (writers[0].1, writers[1].1) {
                    (Some(a), Some(b)) => self.schedule.ordered(SystemPhase::Parallel, a, b),
                    _ => false,
                };
            if writers.len() < 2 || ordered {
                continue;
            }
            let key = conflict.key;
            let component = if key.index() < store.key_count() {
                store.name(key).to_owned()
            } else {
                "a component".to_owned()
            };
            let field = store
                .definition(key)
                .and_then(|def| def.fields.get(usize::from(conflict.field)))
                .map(|field| field.name.clone())
                .unwrap_or_else(|| format!("#{}", conflict.field));
            let record = ConflictRecord {
                phase: SystemPhase::Parallel,
                writers: writers.into_iter().map(|(name, _)| name).collect(),
                component,
                field,
                instance: arena
                    .full_name(conflict.id)
                    .unwrap_or_else(|| "a destroyed instance".to_owned()),
                frames: 1,
            };
            if let Some(text) = self.note_conflict(record) {
                messages.push((false, text));
            }
        }
        messages
    }

    fn note_conflict(&mut self, record: ConflictRecord) -> Option<String> {
        if let Some(known) = self.conflicts.iter_mut().find(|known| {
            known.phase == record.phase
                && known.writers == record.writers
                && known.component == record.component
                && known.field == record.field
        }) {
            known.frames += 1;
            known.instance = record.instance;
            return None;
        }
        if self.conflicts.len() >= CONFLICT_BUDGET {
            self.conflicts_dropped += 1;
            return None;
        }
        let last = record.writers.last().cloned().unwrap_or_default();
        let text = format!(
            "write conflict in {}: {} each wrote {}.{} on {} in one frame, and nothing orders \
             them, so {last}'s value stands. Order them with after/before, or have them write \
             different fields",
            record.phase.name(),
            join_names(&record.writers),
            record.component,
            record.field,
            record.instance,
        );
        self.conflicts.push(record);
        Some(text)
    }

    pub(crate) fn conflicts_dropped(&self) -> u64 {
        self.conflicts_dropped
    }
}

fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

fn shared_write(a: &Tracking, b: &Tracking) -> Option<(InstanceId, ComponentKey, u8)> {
    let overlaps = a.writes.iter().any(|(key, mask)| {
        b.writes
            .iter()
            .any(|(other, other_mask)| key == other && mask & other_mask != 0)
    });
    if !overlaps {
        return None;
    }
    let mut first = a.written.clone();
    first.sort_unstable();
    first.dedup();
    let mut second = b.written.clone();
    second.sort_unstable();
    second.dedup();
    let (mut i, mut j) = (0, 0);
    while i < first.len() && j < second.len() {
        match first[i].cmp(&second[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => return Some(first[i]),
        }
    }
    None
}
