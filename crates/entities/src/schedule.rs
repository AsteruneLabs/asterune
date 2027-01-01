use asterune_platform::time::Instant;

use crate::commands::CommandBuffer;
use crate::component::ComponentId;
use crate::query::{ChunkView, QueryState};
use crate::world::EntityWorld;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Phase(pub u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SystemId(pub u32);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
    pub reads: Vec<ComponentId>,
    pub writes: Vec<ComponentId>,
    pub exclusive: bool,
}

impl Access {
    fn of(queries: &[QueryState]) -> Access {
        let mut access = Access::default();
        for query in queries {
            for &c in query.reads() {
                if !access.reads.contains(&c) {
                    access.reads.push(c);
                }
            }
            for &c in query.writes() {
                if !access.writes.contains(&c) {
                    access.writes.push(c);
                }
            }
        }
        access.reads.sort_unstable();
        access.writes.sort_unstable();
        access
    }

    pub fn conflict(&self, other: &Access) -> Option<Option<ComponentId>> {
        if self.exclusive || other.exclusive {
            return Some(None);
        }
        let hit = self
            .writes
            .iter()
            .find(|c| other.reads.contains(c) || other.writes.contains(c))
            .or_else(|| other.writes.iter().find(|c| self.reads.contains(c)));
        hit.map(|&c| Some(c))
    }
}

pub struct SystemContext<'w> {
    world: &'w EntityWorld,
    queries: &'w mut [QueryState],
    commands: &'w mut CommandBuffer,
    pool: &'w mut Vec<CommandBuffer>,
    tick: u64,
    pub dt: f32,
}

impl SystemContext<'_> {
    pub fn world(&self) -> &EntityWorld {
        self.world
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn commands(&mut self) -> &mut CommandBuffer {
        self.commands
    }

    pub fn query(&mut self, index: usize) -> &mut QueryState {
        &mut self.queries[index]
    }

    pub fn count(&mut self, query: usize) -> usize {
        self.queries[query].count(self.world)
    }

    pub fn for_each_chunk(
        &mut self,
        query: usize,
        mut f: impl FnMut(ChunkView<'_>, &mut CommandBuffer),
    ) {
        let commands = &mut *self.commands;
        // SAFETY: the schedule runs systems with conflicting access apart,
        // and this system's queries are its declared access.
        unsafe { self.queries[query].run(self.world, self.tick, |chunk| f(chunk, commands)) };
    }

    pub fn par_for_each_chunk(
        &mut self,
        query: usize,
        f: impl Fn(ChunkView<'_>, &mut CommandBuffer) + Sync + Send,
    ) {
        // SAFETY: as above.
        unsafe { self.queries[query].par_run_with_commands(self.world, self.tick, self.pool, f) };
    }
}

type ChunkRun = Box<dyn FnMut(&mut SystemContext<'_>) + Send + Sync>;
type ExclusiveRun = Box<dyn FnMut(&mut EntityWorld, f32) + Send + Sync>;

pub enum SystemRun {
    Chunks(ChunkRun),
    Exclusive(ExclusiveRun),
}

struct Entry {
    id: SystemId,
    name: String,
    phase: Phase,
    queries: Vec<QueryState>,
    access: Access,
    run: SystemRun,
    commands: CommandBuffer,
    pool: Vec<CommandBuffer>,
    pool_peak: (usize, usize),
    enabled: bool,
    ms: f32,
    rows: u64,
    batch: u32,
}

#[derive(Clone, Debug)]
pub struct SystemReport {
    pub id: SystemId,
    pub name: String,
    pub phase: Phase,
    pub ms: f32,
    pub rows: u64,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub exclusive: bool,
    pub batch: u32,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleConflict {
    pub phase: Phase,
    pub first: String,
    pub second: String,
    pub component: Option<String>,
}

#[derive(Default)]
pub struct Schedule {
    systems: Vec<Entry>,
    next: u32,
    batches: Vec<(Phase, Vec<Vec<usize>>)>,
    dirty: bool,
}

impl Schedule {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.systems.len()
    }

    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }

    pub fn add(
        &mut self,
        name: &str,
        phase: Phase,
        queries: Vec<QueryState>,
        run: impl FnMut(&mut SystemContext<'_>) + Send + Sync + 'static,
    ) -> SystemId {
        let access = Access::of(&queries);
        self.push(
            name,
            phase,
            queries,
            access,
            SystemRun::Chunks(Box::new(run)),
        )
    }

    pub fn add_exclusive(
        &mut self,
        name: &str,
        phase: Phase,
        run: impl FnMut(&mut EntityWorld, f32) + Send + Sync + 'static,
    ) -> SystemId {
        let access = Access {
            exclusive: true,
            ..Access::default()
        };
        self.push(
            name,
            phase,
            Vec::new(),
            access,
            SystemRun::Exclusive(Box::new(run)),
        )
    }

    fn push(
        &mut self,
        name: &str,
        phase: Phase,
        queries: Vec<QueryState>,
        access: Access,
        run: SystemRun,
    ) -> SystemId {
        let id = SystemId(self.next);
        self.next += 1;
        self.systems.push(Entry {
            id,
            name: name.to_owned(),
            phase,
            queries,
            access,
            run,
            commands: CommandBuffer::new(),
            pool: Vec::new(),
            pool_peak: (0, 0),
            enabled: true,
            ms: 0.0,
            rows: 0,
            batch: 0,
        });
        self.dirty = true;
        self.plan();
        id
    }

    pub fn remove(&mut self, id: SystemId) -> bool {
        let before = self.systems.len();
        self.systems.retain(|s| s.id != id);
        self.dirty = true;
        self.plan();
        self.systems.len() != before
    }

    pub fn set_enabled(&mut self, id: SystemId, enabled: bool) {
        if let Some(system) = self.systems.iter_mut().find(|s| s.id == id) {
            system.enabled = enabled;
            if !enabled {
                system.ms = 0.0;
                system.rows = 0;
            }
        }
    }

    pub fn has_phase(&self, phase: Phase) -> bool {
        self.systems.iter().any(|s| s.phase == phase)
    }

    fn plan(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        self.batches.clear();
        let mut phases: Vec<Phase> = self.systems.iter().map(|s| s.phase).collect();
        phases.sort_unstable();
        phases.dedup();
        for phase in phases {
            let mut batches: Vec<Vec<usize>> = Vec::new();
            let members: Vec<usize> = (0..self.systems.len())
                .filter(|&i| self.systems[i].phase == phase)
                .collect();
            for (k, &i) in members.iter().enumerate() {
                let batch = members[..k]
                    .iter()
                    .filter(|&&j| {
                        self.systems[i]
                            .access
                            .conflict(&self.systems[j].access)
                            .is_some()
                    })
                    .map(|&j| self.systems[j].batch as usize + 1)
                    .max()
                    .unwrap_or(0);
                self.systems[i].batch = batch as u32;
                if batches.len() <= batch {
                    batches.resize_with(batch + 1, Vec::new);
                }
                batches[batch].push(i);
            }
            self.batches.push((phase, batches));
        }
    }

    pub fn run_phase(&mut self, world: &mut EntityWorld, phase: Phase, dt: f32) {
        self.plan();
        let Some(slot) = self.batches.iter().position(|(p, _)| *p == phase) else {
            return;
        };
        let batches = std::mem::take(&mut self.batches[slot].1);
        let systems = &mut self.systems;
        let mut run = |world: &mut EntityWorld| {
            for batch in &batches {
                if batch.len() == 1
                    || batch
                        .iter()
                        .any(|&i| matches!(systems[i].run, SystemRun::Exclusive(_)))
                {
                    for &i in batch {
                        run_entry(&mut systems[i], world, dt);
                    }
                    continue;
                }
                let entries = SendPtr(systems.as_mut_ptr());
                let shared: &EntityWorld = world;
                run_batch(&entries, batch, shared, dt);
            }
        };
        if rayon::current_thread_index().is_some() {
            run(world);
        } else {
            let pool = PoolPtr(world);
            rayon::scope(|_| {
                let pool = &pool;
                // SAFETY: the scope blocks this thread until the closure is
                // done, so the world is borrowed for no longer than `world`.
                run(unsafe { &mut *pool.0 })
            });
        }
        self.batches[slot].1 = batches;
        for entry in self.systems.iter_mut().filter(|s| s.phase == phase) {
            entry.commands.apply(world);
            for buffer in &entry.pool {
                let (ops, bytes) = buffer.held();
                entry.pool_peak = (entry.pool_peak.0.max(ops), entry.pool_peak.1.max(bytes));
            }
            for buffer in &mut entry.pool {
                buffer.apply(world);
                buffer.keep_room(entry.pool_peak.0 * 2, entry.pool_peak.1 * 2);
            }
        }
        world.maintain();
    }

    pub fn reports(&self, world: &EntityWorld) -> Vec<SystemReport> {
        let name = |c: &ComponentId| world.registry().info(*c).name.clone();
        self.systems
            .iter()
            .map(|s| SystemReport {
                id: s.id,
                name: s.name.clone(),
                phase: s.phase,
                ms: s.ms,
                rows: s.rows,
                reads: s
                    .access
                    .reads
                    .iter()
                    .filter(|c| !s.access.writes.contains(c))
                    .map(name)
                    .collect(),
                writes: s.access.writes.iter().map(name).collect(),
                exclusive: s.access.exclusive,
                batch: s.batch,
                enabled: s.enabled,
            })
            .collect()
    }

    pub fn conflicts(&self, world: &EntityWorld) -> Vec<ScheduleConflict> {
        let mut out = Vec::new();
        for (i, a) in self.systems.iter().enumerate() {
            for b in &self.systems[i + 1..] {
                if a.phase != b.phase {
                    continue;
                }
                if let Some(component) = a.access.conflict(&b.access) {
                    out.push(ScheduleConflict {
                        phase: a.phase,
                        first: a.name.clone(),
                        second: b.name.clone(),
                        component: component.map(|c| world.registry().info(c).name.clone()),
                    });
                }
            }
        }
        out
    }
}

fn run_batch(entries: &SendPtr, batch: &[usize], shared: &EntityWorld, dt: f32) {
    match batch {
        [] => {}
        [i] => {
            // SAFETY: each index of a batch is distinct, so each task has its
            // own entry; the batch's systems don't conflict, so the shared
            // world is safe to write through their queries.
            let entry = unsafe { &mut *entries.at(*i) };
            run_shared(entry, shared, dt);
        }
        _ => {
            let (left, right) = batch.split_at(batch.len() / 2);
            rayon::join(
                || run_batch(entries, left, shared, dt),
                || run_batch(entries, right, shared, dt),
            );
        }
    }
}

struct PoolPtr(*mut EntityWorld);
// SAFETY: hands the world to the pool thread that runs the phase while this
// thread waits.
unsafe impl Sync for PoolPtr {}
unsafe impl Send for PoolPtr {}

struct SendPtr(*mut Entry);

impl SendPtr {
    /// # Safety
    /// `index` is in bounds of the entries the pointer is to.
    unsafe fn at(&self, index: usize) -> *mut Entry {
        // SAFETY: as the caller promises.
        unsafe { self.0.add(index) }
    }
}
// SAFETY: used only to hand distinct entries to scoped tasks.
unsafe impl Sync for SendPtr {}
unsafe impl Send for SendPtr {}

fn run_entry(entry: &mut Entry, world: &mut EntityWorld, dt: f32) {
    if !entry.enabled {
        return;
    }
    if let SystemRun::Exclusive(run) = &mut entry.run {
        let start = Instant::now();
        run(world, dt);
        entry.ms = start.elapsed().as_secs_f32() * 1000.0;
        entry.rows = 0;
        return;
    }
    run_shared(entry, world, dt);
}

fn run_shared(entry: &mut Entry, world: &EntityWorld, dt: f32) {
    if !entry.enabled {
        return;
    }
    let SystemRun::Chunks(run) = &mut entry.run else {
        unreachable!("exclusive systems run alone");
    };
    let start = Instant::now();
    let tick = world.next_tick();
    let mut context = SystemContext {
        world,
        queries: &mut entry.queries,
        commands: &mut entry.commands,
        pool: &mut entry.pool,
        tick,
        dt,
    };
    run(&mut context);
    entry.ms = start.elapsed().as_secs_f32() * 1000.0;
    entry.rows = entry.queries.iter().map(QueryState::rows_visited).sum();
}
