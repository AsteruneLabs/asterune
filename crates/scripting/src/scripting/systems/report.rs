use serde::{Deserialize, Serialize};

use super::runtime::SystemRuntime;
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::schedule::{EngineSystem, Role, ScriptSystem, SystemTimings, frame_order};
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree;
use crate::system_phase::SystemPhase;
use crate::system_phase::SystemPlace;
use crate::system_phase::system_place;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ScheduleError {
    pub message: String,
    pub count: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ScheduleEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub stage: String,
    pub phase: String,
    pub order: u32,
    pub time_ms: f64,
    pub average_ms: f64,
    pub rows: u64,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub errors: Vec<ScheduleError>,
    pub status: String,
    pub interval: f64,
    pub sets: Vec<String>,
    pub parallel: bool,
    #[serde(skip)]
    pub instance: Option<InstanceId>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ScheduleConflict {
    pub phase: String,
    pub writers: Vec<String>,
    pub component: String,
    pub field: String,
    pub instance: String,
    pub frames: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ScheduleReport {
    pub role: String,
    pub systems: Vec<ScheduleEntry>,
    pub conflicts: Vec<ScheduleConflict>,
    pub conflicts_dropped: u64,
    #[serde(default)]
    pub entities: crate::entities::EntityWorldReport,
}

impl ScheduleReport {}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Client => "Client",
        Role::Server => "Server",
        Role::Solo => "Solo",
    }
}

fn slot_phase(system: EngineSystem) -> Option<SystemPhase> {
    match system {
        EngineSystem::Script(ScriptSystem::PreAnimationSystems) => {
            Some(SystemPhase::BeforeAnimation)
        }
        EngineSystem::Script(ScriptSystem::PreSimulationSystems) => {
            Some(SystemPhase::BeforeSimulation)
        }
        EngineSystem::Script(ScriptSystem::ParallelPhase) => Some(SystemPhase::Parallel),
        EngineSystem::Script(ScriptSystem::PostSimulationSystems) => Some(SystemPhase::Update),
        EngineSystem::Script(ScriptSystem::PreRenderSystems) => Some(SystemPhase::Render),
        _ => None,
    }
}

fn astra_entry(
    runtime: &SystemRuntime,
    arena: &InstanceArena,
    id: InstanceId,
    order: u32,
    status: String,
) -> Option<ScheduleEntry> {
    let entry = runtime.entry(id)?;
    let stats = &entry.stats;
    Some(ScheduleEntry {
        name: arena
            .get(id)
            .map(|node| node.name.clone())
            .unwrap_or_default(),
        path: arena.full_name(id).unwrap_or_default(),
        kind: "Astra".to_owned(),
        stage: entry.phase.stage().label().to_owned(),
        phase: entry.phase.name().to_owned(),
        order,
        time_ms: stats.last_ms,
        average_ms: stats.average_ms,
        rows: stats.rows,
        reads: stats.reads.iter().cloned().collect(),
        writes: stats.writes.iter().cloned().collect(),
        errors: stats
            .errors
            .iter()
            .map(|(message, count)| ScheduleError {
                message: message.clone(),
                count: *count,
            })
            .collect(),
        status,
        interval: entry.interval,
        sets: entry.sets.clone(),
        parallel: entry.phase == SystemPhase::Parallel,
        instance: Some(id),
    })
}

pub(crate) fn build(
    runtime: &SystemRuntime,
    arena: &InstanceArena,
    entities: &crate::entities::Entities,
    role: Role,
    timings: &SystemTimings,
) -> ScheduleReport {
    let entity_rows = entities.schedule_rows();
    let entity_conflicts = entities.schedule_conflicts();
    let mut systems = Vec::new();
    for system in frame_order() {
        let spec = system.spec();
        if !role.runs(spec.hosts) {
            continue;
        }
        systems.push(ScheduleEntry {
            name: spec.label.to_owned(),
            kind: "Engine".to_owned(),
            stage: spec.stage.label().to_owned(),
            time_ms: f64::from(timings.get(system)),
            average_ms: f64::from(timings.get(system)),
            status: "Running".to_owned(),
            ..ScheduleEntry::default()
        });
        let Some(phase) = slot_phase(system) else {
            continue;
        };
        for (position, row) in entity_rows
            .iter()
            .filter(|row| row.phase == phase)
            .enumerate()
        {
            systems.push(ScheduleEntry {
                name: row.name.clone(),
                kind: "Entity".to_owned(),
                stage: phase.stage().label().to_owned(),
                phase: phase.name().to_owned(),
                order: position as u32 + 1,
                time_ms: f64::from(row.ms),
                average_ms: f64::from(row.ms),
                rows: row.rows,
                reads: row.reads.clone(),
                writes: row.writes.clone(),
                status: if row.enabled { "Running" } else { "Overridden" }.to_owned(),
                parallel: true,
                sets: std::iter::once(format!("batch {}", row.batch + 1))
                    .chain(
                        entity_conflicts
                            .iter()
                            .filter(|(p, c)| *p == phase && c.second == row.name)
                            .map(|(_, c)| match &c.component {
                                Some(component) => format!("after {} ({component})", c.first),
                                None => format!("after {}", c.first),
                            }),
                    )
                    .collect(),
                ..ScheduleEntry::default()
            });
        }
        for (position, id) in runtime.schedule.phases[phase.index()].iter().enumerate() {
            if let Some(entry) = astra_entry(
                runtime,
                arena,
                *id,
                position as u32 + 1,
                "Running".to_owned(),
            ) {
                systems.push(entry);
            }
        }
        for (id, reason) in &runtime.schedule.stopped {
            if runtime.entry(*id).is_some_and(|entry| entry.phase == phase)
                && let Some(entry) = astra_entry(runtime, arena, *id, 0, reason.clone())
            {
                systems.push(entry);
            }
        }
    }
    for node in arena.iter() {
        if node.class != ClassId::System || runtime.entry(node.id).is_some() {
            continue;
        }
        let status = match system_place(arena, node.id) {
            Some(SystemPlace::Template) => continue,
            None => crate::system_phase::INERT_SYSTEM.to_owned(),
            Some(_) => match &node.component {
                InstanceComponent::Script(script) if script.disabled => "Disabled".to_owned(),
                InstanceComponent::Script(script) if script.source.trim().is_empty() => {
                    "Empty: its source returns nothing".to_owned()
                }
                _ => "Not started: its source failed, or has not returned System.define yet"
                    .to_owned(),
            },
        };
        systems.push(ScheduleEntry {
            name: node.name.clone(),
            path: arena.full_name(node.id).unwrap_or_default(),
            kind: "Astra".to_owned(),
            status,
            instance: Some(node.id),
            ..ScheduleEntry::default()
        });
    }
    ScheduleReport {
        role: role_name(role).to_owned(),
        systems,
        conflicts: runtime
            .conflicts
            .iter()
            .map(|record| ScheduleConflict {
                phase: record.phase.name().to_owned(),
                writers: record.writers.clone(),
                component: record.component.clone(),
                field: record.field.clone(),
                instance: record.instance.clone(),
                frames: record.frames,
            })
            .collect(),
        conflicts_dropped: runtime.conflicts_dropped(),
        entities: entities.report(arena),
    }
}

pub(crate) fn to_lua(
    lua: &mlua::Lua,
    ctx: &Ctx,
    report: &ScheduleReport,
) -> mlua::Result<mlua::Table> {
    let strings = |list: &[String]| -> mlua::Result<mlua::Table> {
        let table = lua.create_table_with_capacity(list.len(), 0)?;
        for item in list {
            table.raw_push(item.as_str())?;
        }
        Ok(table)
    };
    let systems = lua.create_table_with_capacity(report.systems.len(), 0)?;
    for entry in &report.systems {
        let row = lua.create_table()?;
        row.set("Name", entry.name.as_str())?;
        row.set("Path", entry.path.as_str())?;
        row.set("Kind", entry.kind.as_str())?;
        row.set("Stage", entry.stage.as_str())?;
        row.set("Phase", entry.phase.as_str())?;
        row.set("Order", entry.order)?;
        row.set("TimeMs", entry.time_ms)?;
        row.set("AverageMs", entry.average_ms)?;
        row.set("Rows", entry.rows)?;
        row.set("Reads", strings(&entry.reads)?)?;
        row.set("Writes", strings(&entry.writes)?)?;
        let errors = lua.create_table_with_capacity(entry.errors.len(), 0)?;
        for error in &entry.errors {
            let item = lua.create_table()?;
            item.set("Message", error.message.as_str())?;
            item.set("Count", error.count)?;
            errors.raw_push(item)?;
        }
        row.set("Errors", errors)?;
        row.set("Status", entry.status.as_str())?;
        row.set("Interval", entry.interval)?;
        row.set("Sets", strings(&entry.sets)?)?;
        row.set("Parallel", entry.parallel)?;
        if let Some(id) = entry.instance {
            row.set("Instance", tree::instance_value(lua, ctx, id)?)?;
        }
        systems.raw_push(row)?;
    }
    let conflicts = lua.create_table_with_capacity(report.conflicts.len(), 0)?;
    for conflict in &report.conflicts {
        let row = lua.create_table()?;
        row.set("Phase", conflict.phase.as_str())?;
        row.set("Writers", strings(&conflict.writers)?)?;
        row.set("Component", conflict.component.as_str())?;
        row.set("Field", conflict.field.as_str())?;
        row.set("Instance", conflict.instance.as_str())?;
        row.set("Frames", conflict.frames)?;
        conflicts.raw_push(row)?;
    }
    let table = lua.create_table()?;
    table.set("Role", report.role.as_str())?;
    table.set("Systems", systems)?;
    table.set("Conflicts", conflicts)?;
    table.set("ConflictsDropped", report.conflicts_dropped)?;
    let entities = serde_json::to_value(&report.entities).map_err(mlua::Error::external)?;
    table.set(
        "Entities",
        crate::scripting::services::json::json_to_lua(lua, entities)?,
    )?;
    Ok(table)
}
