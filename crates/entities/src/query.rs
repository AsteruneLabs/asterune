use asterune_platform::time::Instant;
use std::cell::Cell as StdCell;
use std::sync::atomic::Ordering;

use rayon::prelude::*;

use crate::archetype::{Archetype, ArchetypeId};
use crate::cell::{Cell, Region};
use crate::chunk::Chunk;
use crate::commands::CommandBuffer;
use crate::component::{Component, ComponentId, Field, FieldKind, FieldType};
use crate::entity::{Entity, OwnerId};
use crate::world::{EntityWorld, Table, TableId};

const MIN_SPLIT: usize = 4;

const JOB_TARGET_NS: f64 = 40_000.0;

const MAX_JOBS_PER_THREAD: usize = 4;

#[derive(Clone, Debug, Default)]
pub(crate) struct Terms {
    pub required: Vec<ComponentId>,
    pub without: Vec<ComponentId>,
    pub reads: Vec<ComponentId>,
    pub writes: Vec<ComponentId>,
    pub changed: Vec<ComponentId>,
}

impl Terms {
    fn matches(&self, archetype: &Archetype) -> bool {
        self.required.iter().all(|&c| archetype.contains(c))
            && !self.without.iter().any(|&c| archetype.contains(c))
    }
}

pub struct QueryState {
    world: u64,
    pub(crate) terms: Terms,
    region: Region,
    matched: Vec<ArchetypeId>,
    seen: usize,
    last_run: u64,
    rows: u64,
    chunks: Vec<(u32, u32, u32, u32)>,
    whole: Vec<(u32, u32, u32, u32)>,
    jobs: Vec<u32>,
    spare_buffers: Vec<CommandBuffer>,
    ns_per_row: f64,
}

pub struct QueryBuilder<'w> {
    world: &'w mut EntityWorld,
    terms: Terms,
    region: Region,
}

impl EntityWorld {
    pub fn read_query(&self, required: &[ComponentId], maybe: &[ComponentId]) -> QueryState {
        let mut terms = Terms::default();
        for &id in required {
            add(&mut terms.required, id);
            add(&mut terms.reads, id);
        }
        for &id in maybe {
            add(&mut terms.reads, id);
        }
        terms.required.sort_unstable();
        QueryState {
            world: self.id,
            terms,
            region: Region::All,
            matched: Vec::new(),
            seen: 0,
            last_run: 0,
            rows: 0,
            chunks: Vec::new(),
            whole: Vec::new(),
            jobs: Vec::new(),
            spare_buffers: Vec::new(),
            ns_per_row: 0.0,
        }
    }

    pub fn read_query_without(
        &self,
        required: &[ComponentId],
        without: &[ComponentId],
    ) -> QueryState {
        let mut query = self.read_query(required, &[]);
        for &id in without {
            add(&mut query.terms.without, id);
        }
        query
    }

    pub fn query(&mut self) -> QueryBuilder<'_> {
        QueryBuilder {
            world: self,
            terms: Terms::default(),
            region: Region::All,
        }
    }
}

fn add(list: &mut Vec<ComponentId>, id: ComponentId) {
    if !list.contains(&id) {
        list.push(id);
    }
}

impl QueryBuilder<'_> {
    pub fn read<C: Component>(self) -> Self {
        let id = self.world.register::<C>();
        self.read_id(id)
    }

    pub fn write<C: Component>(self) -> Self {
        let id = self.world.register::<C>();
        self.write_id(id)
    }

    pub fn with<C: Component>(self) -> Self {
        let id = self.world.register::<C>();
        self.with_id(id)
    }

    pub fn without<C: Component>(self) -> Self {
        let id = self.world.register::<C>();
        self.without_id(id)
    }

    pub fn maybe_read<C: Component>(self) -> Self {
        let id = self.world.register::<C>();
        self.maybe_read_id(id)
    }

    pub fn maybe_write<C: Component>(self) -> Self {
        let id = self.world.register::<C>();
        self.maybe_write_id(id)
    }

    pub fn changed<C: Component>(self) -> Self {
        let id = self.world.register::<C>();
        self.changed_id(id)
    }

    pub fn read_id(mut self, id: ComponentId) -> Self {
        add(&mut self.terms.required, id);
        add(&mut self.terms.reads, id);
        self
    }

    pub fn write_id(mut self, id: ComponentId) -> Self {
        add(&mut self.terms.required, id);
        add(&mut self.terms.reads, id);
        add(&mut self.terms.writes, id);
        self
    }

    pub fn with_id(mut self, id: ComponentId) -> Self {
        add(&mut self.terms.required, id);
        self
    }

    pub fn without_id(mut self, id: ComponentId) -> Self {
        add(&mut self.terms.without, id);
        self
    }

    pub fn maybe_read_id(mut self, id: ComponentId) -> Self {
        add(&mut self.terms.reads, id);
        self
    }

    pub fn maybe_write_id(mut self, id: ComponentId) -> Self {
        add(&mut self.terms.reads, id);
        add(&mut self.terms.writes, id);
        self
    }

    pub fn changed_id(mut self, id: ComponentId) -> Self {
        add(&mut self.terms.required, id);
        add(&mut self.terms.reads, id);
        add(&mut self.terms.changed, id);
        self
    }

    pub fn region(mut self, region: Region) -> Self {
        self.region = region;
        self
    }

    pub fn build(self) -> QueryState {
        let mut terms = self.terms;
        terms.required.sort_unstable();
        assert!(
            !terms.required.iter().any(|c| terms.without.contains(c)),
            "a query can't both require and exclude a component"
        );
        QueryState {
            world: self.world.id,
            terms,
            region: self.region,
            matched: Vec::new(),
            seen: 0,
            last_run: 0,
            rows: 0,
            chunks: Vec::new(),
            whole: Vec::new(),
            jobs: Vec::new(),
            spare_buffers: Vec::new(),
            ns_per_row: 0.0,
        }
    }
}

impl QueryState {
    pub fn reads(&self) -> &[ComponentId] {
        &self.terms.reads
    }

    pub fn writes(&self) -> &[ComponentId] {
        &self.terms.writes
    }

    pub fn region(&self) -> &Region {
        &self.region
    }

    pub fn set_region(&mut self, region: Region) {
        self.region = region;
    }

    pub fn rows_visited(&self) -> u64 {
        self.rows
    }

    pub fn last_run(&self) -> u64 {
        self.last_run
    }

    fn update(&mut self, world: &EntityWorld) {
        assert_eq!(
            self.world, world.id,
            "a query is used with the world it was built for"
        );
        for archetype in &world.archetypes[self.seen..] {
            if self.terms.matches(archetype) {
                self.matched.push(archetype.id);
            }
        }
        self.seen = world.archetypes.len();
    }

    #[inline]
    fn admits_chunk(&self, archetype: &Archetype, chunk: &Chunk) -> bool {
        self.terms.changed.is_empty()
            || self.terms.changed.iter().any(|&c| {
                let index = archetype.component_index(c).expect("required");
                chunk.tick(index).load(Ordering::Relaxed) > self.last_run
            })
    }

    fn visit<'w>(
        &self,
        world: &'w EntityWorld,
        mut f: impl FnMut(&'w Archetype, &'w Table, (u32, u32), &'w Chunk),
    ) {
        let size = world.cell_size();
        for &a in &self.matched {
            let archetype = &world.archetypes[a.0 as usize];
            for &t in &archetype.tables {
                let table = &world.tables[t.0 as usize];
                if table.len == 0 || !self.region.admits(table.cell, size) {
                    continue;
                }
                for (c, chunk) in table.chunks.iter().enumerate() {
                    if self.admits_chunk(archetype, chunk) {
                        f(archetype, table, (t.0, c as u32), chunk);
                    }
                }
            }
        }
    }

    pub fn count(&mut self, world: &EntityWorld) -> usize {
        self.update(world);
        let size = world.cell_size();
        let mut count = 0;
        for &a in &self.matched {
            for &t in &world.archetypes[a.0 as usize].tables {
                let table = &world.tables[t.0 as usize];
                if self.region.admits(table.cell, size) {
                    count += table.len as usize;
                }
            }
        }
        count
    }

    pub fn for_each_chunk(&mut self, world: &mut EntityWorld, f: impl FnMut(ChunkView<'_>)) {
        let tick = world.next_tick();
        // SAFETY: `&mut EntityWorld`: nothing else touches it.
        unsafe { self.run(world, tick, f) }
    }

    pub fn par_for_each_chunk(
        &mut self,
        world: &mut EntityWorld,
        f: impl Fn(ChunkView<'_>) + Sync + Send,
    ) {
        let tick = world.next_tick();
        // SAFETY: as above.
        unsafe { self.par_run(world, tick, f) }
    }

    /// # Panics
    ///
    /// If the query writes.
    pub fn for_each_chunk_ref(&mut self, world: &EntityWorld, f: impl FnMut(ChunkView<'_>)) {
        assert!(self.terms.writes.is_empty(), "a shared world is read-only");
        let tick = world.next_tick();
        // SAFETY: the query only reads.
        unsafe { self.run(world, tick, f) }
    }

    /// # Safety
    ///
    /// Nothing else reads what this query writes or writes what it reads
    /// until it returns (the scheduler's access rules).
    pub unsafe fn run(&mut self, world: &EntityWorld, tick: u64, mut f: impl FnMut(ChunkView<'_>)) {
        self.update(world);
        let mut rows = 0u64;
        let terms = &self.terms;
        self.visit(world, |archetype, table, key, chunk| {
            rows += chunk.len as u64;
            f(ChunkView::new(
                archetype, table, key, chunk, terms, tick, 0, chunk.len,
            ));
        });
        self.rows = rows;
        self.last_run = tick;
    }

    /// # Safety
    ///
    /// As for [`run`](Self::run).
    pub unsafe fn par_run(
        &mut self,
        world: &EntityWorld,
        tick: u64,
        f: impl Fn(ChunkView<'_>) + Sync + Send,
    ) {
        let mut buffers = std::mem::take(&mut self.spare_buffers);
        // SAFETY: the caller's contract.
        unsafe { self.par_run_with_commands(world, tick, &mut buffers, |chunk, _| f(chunk)) };
        self.spare_buffers = buffers;
    }

    /// Parallel visit where each job records structural changes in its own
    /// command buffer. Jobs cover consecutive rows and their buffers come
    /// back in row order, so applying them in order gives the same result as
    /// a sequential visit, whatever the thread count or the split.
    ///
    /// The split follows the query's measured cost per row: jobs of about
    /// `JOB_TARGET` of work, so a light query over a few thousand rows runs
    /// on this thread and a heavy one over a few hundred spreads over the
    /// pool.
    ///
    /// # Safety
    ///
    /// As for [`run`](Self::run).
    pub unsafe fn par_run_with_commands(
        &mut self,
        world: &EntityWorld,
        tick: u64,
        buffers: &mut Vec<CommandBuffer>,
        f: impl Fn(ChunkView<'_>, &mut CommandBuffer) + Sync + Send,
    ) {
        let rows = self.collect_chunks(world);
        let slices = self.jobs.len() - 1;
        if buffers.len() < slices {
            let (ops, bytes) = buffers
                .iter()
                .map(CommandBuffer::room)
                .fold((0, 0), |(a, b), (c, d)| (a.max(c), b.max(d)));
            let maximum = rayon::current_num_threads() * MAX_JOBS_PER_THREAD;
            buffers.resize_with(maximum.max(slices), || {
                let mut buffer = CommandBuffer::new();
                buffer.keep_room(ops, bytes);
                buffer
            });
        }
        let terms = &self.terms;
        let (chunks, jobs) = (&self.chunks, &self.jobs);
        let job = |job: usize, commands: &mut CommandBuffer| -> u64 {
            let started = Instant::now();
            for &(t, c, start, end) in &chunks[jobs[job] as usize..jobs[job + 1] as usize] {
                let table = &world.tables[t as usize];
                let archetype = &world.archetypes[table.archetype.0 as usize];
                let chunk = &table.chunks[c as usize];
                f(
                    ChunkView::new(archetype, table, (t, c), chunk, terms, tick, start, end),
                    commands,
                );
            }
            started.elapsed().as_nanos() as u64
        };
        let work = if slices == 1 {
            job(0, &mut buffers[0])
        } else {
            (0..slices)
                .into_par_iter()
                .zip(buffers[..slices].par_iter_mut())
                .with_max_len(1)
                .map(|(index, commands)| job(index, commands))
                .sum()
        };
        self.rows = rows as u64;
        self.last_run = tick;
        if rows > 0 {
            let ns = work as f64 / rows as f64;
            self.ns_per_row = if self.ns_per_row > 0.0 {
                0.5 * (self.ns_per_row + ns)
            } else {
                ns
            };
        }
    }

    fn collect_chunks(&mut self, world: &EntityWorld) -> usize {
        self.update(world);
        let mut whole = std::mem::take(&mut self.whole);
        whole.clear();
        let mut rows = 0usize;
        let size = world.cell_size();
        for &a in &self.matched {
            let archetype = &world.archetypes[a.0 as usize];
            for &t in &archetype.tables {
                let table = &world.tables[t.0 as usize];
                if table.len == 0 || !self.region.admits(table.cell, size) {
                    continue;
                }
                for (c, chunk) in table.chunks.iter().enumerate() {
                    if self.admits_chunk(archetype, chunk) {
                        whole.push((t.0, c as u32, 0, chunk.len));
                        rows += chunk.len as usize;
                    }
                }
            }
        }
        let threads = rayon::current_num_threads();
        let most = (rows / MIN_SPLIT).clamp(1, threads * MAX_JOBS_PER_THREAD);
        let parts = if self.ns_per_row > 0.0 {
            let wanted = (self.ns_per_row * rows as f64 / JOB_TARGET_NS).ceil() as usize;
            if wanted <= 1 {
                1
            } else {
                wanted.div_ceil(threads).max(1) * threads
            }
        } else {
            threads * 2
        }
        .min(most);
        self.jobs.clear();
        self.chunks.clear();
        self.jobs.reserve(most + 1);
        self.chunks.reserve(whole.len() + most);
        self.jobs.push(0);
        let mut cut = 1;
        let mut next = rows.div_ceil(parts);
        let mut seen = 0usize;
        for &(t, c, first, end) in &whole {
            let mut start = first as usize;
            while start < end as usize {
                let stop = (end as usize).min(start + (next - seen));
                self.chunks.push((t, c, start as u32, stop as u32));
                seen += stop - start;
                start = stop;
                if seen == next && cut < parts {
                    self.jobs.push(self.chunks.len() as u32);
                    cut += 1;
                    next = (rows * cut).div_ceil(parts);
                }
            }
        }
        if *self.jobs.last().expect("a start") as usize != self.chunks.len() || self.jobs.len() == 1
        {
            self.jobs.push(self.chunks.len() as u32);
        }
        self.whole = whole;
        rows
    }

    pub fn ns_per_row(&self) -> f64 {
        self.ns_per_row
    }
}

pub struct ChunkView<'a> {
    archetype: &'a Archetype,
    table: &'a Table,
    key: (u32, u32),
    chunk: &'a Chunk,
    terms: &'a Terms,
    tick: u64,
    start: u32,
    len: u32,
    shared: StdCell<u64>,
    exclusive: StdCell<u64>,
}

impl<'a> ChunkView<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        archetype: &'a Archetype,
        table: &'a Table,
        key: (u32, u32),
        chunk: &'a Chunk,
        terms: &'a Terms,
        tick: u64,
        start: u32,
        end: u32,
    ) -> Self {
        ChunkView {
            archetype,
            table,
            key,
            chunk,
            terms,
            tick,
            start,
            len: end - start,
            shared: StdCell::new(0),
            exclusive: StdCell::new(0),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len as usize
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn first_row(&self) -> usize {
        self.start as usize
    }

    #[inline]
    pub fn entities(&self) -> &'a [Entity] {
        &self.chunk.entities(self.archetype)[self.start as usize..(self.start + self.len) as usize]
    }

    #[inline]
    fn column_base(&self, column: usize) -> *mut u8 {
        let size = self.archetype.columns[column].size as usize;
        // SAFETY: `start` is within the chunk's written rows.
        unsafe {
            self.chunk
                .column_ptr(self.archetype, column)
                .add(self.start as usize * size)
        }
    }

    pub fn key(&self) -> (TableId, u32) {
        (TableId(self.key.0), self.key.1)
    }

    pub fn chunk_len(&self) -> usize {
        self.chunk.len as usize
    }

    pub fn capacity(&self) -> usize {
        self.archetype.capacity as usize
    }

    pub fn cell(&self) -> Cell {
        self.table.cell
    }

    pub fn owner(&self) -> OwnerId {
        self.table.owner
    }

    pub fn archetype(&self) -> &'a Archetype {
        self.archetype
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn has(&self, component: ComponentId) -> bool {
        self.archetype.contains(component)
    }

    pub fn reads_component(&self, component: ComponentId) -> bool {
        self.terms.reads.contains(&component)
    }

    pub fn writes_component(&self, component: ComponentId) -> bool {
        self.terms.writes.contains(&component)
    }

    pub fn changed_tick(&self, component: ComponentId) -> Option<u64> {
        let index = self.archetype.component_index(component)?;
        Some(self.chunk.tick(index).load(Ordering::Relaxed))
    }

    pub fn field_changed_tick<T: FieldType>(&self, field: Field<T>) -> Option<u64> {
        let column = self.column(field.component, field.index)?;
        Some(self.chunk.field_tick(self.archetype, column))
    }

    #[inline]
    fn column(&self, component: ComponentId, field: u16) -> Option<usize> {
        self.archetype.column_index(component, field)
    }

    #[inline]
    fn borrow(&self, column: usize, exclusive: bool) {
        let bit = 1u64 << column;
        if self.exclusive.get() & bit != 0 || (exclusive && self.shared.get() & bit != 0) {
            panic!("a chunk column is borrowed twice");
        }
        if exclusive {
            self.exclusive.set(self.exclusive.get() | bit);
        } else {
            self.shared.set(self.shared.get() | bit);
        }
    }

    /// # Panics
    ///
    /// If the query didn't declare a read of the component, or the column is
    /// borrowed mutably.
    #[inline]
    pub fn try_read<T: FieldType>(&self, field: Field<T>) -> Option<&'a [T]> {
        assert!(
            self.terms.reads.contains(&field.component),
            "the query doesn't read this component"
        );
        let column = self.column(field.component, field.index)?;
        self.borrow(column, false);
        // SAFETY: the column holds `len` written `T`s (Field<T> is typed by
        // its registration), and the scheduler keeps writers away.
        Some(unsafe {
            std::slice::from_raw_parts(self.column_base(column).cast::<T>(), self.len())
        })
    }

    /// # Panics
    ///
    /// As for `try_read`, and if the chunk lacks the component.
    #[inline]
    pub fn read<T: FieldType>(&self, field: Field<T>) -> &'a [T] {
        self.try_read(field).expect("the chunk has the component")
    }

    /// Marks the component changed in this chunk.
    ///
    /// # Panics
    ///
    /// If the query didn't declare a write of the component, or the column
    /// is borrowed already.
    #[inline]
    #[allow(clippy::mut_from_ref)]
    pub fn try_write<T: FieldType>(&self, field: Field<T>) -> Option<&'a mut [T]> {
        assert!(
            self.terms.writes.contains(&field.component),
            "the query doesn't write this component"
        );
        let column = self.column(field.component, field.index)?;
        self.borrow(column, true);
        self.chunk.mark_column(self.archetype, column, self.tick);
        // SAFETY: as for `try_read`; the borrow flags make this the only
        // reference to the column through this view, and chunks are visited
        // by one task each.
        Some(unsafe {
            std::slice::from_raw_parts_mut(self.column_base(column).cast::<T>(), self.len())
        })
    }

    #[inline]
    #[allow(clippy::mut_from_ref)]
    pub fn write<T: FieldType>(&self, field: Field<T>) -> &'a mut [T] {
        self.try_write(field).expect("the chunk has the component")
    }

    /// The raw column of a field, for script bindings that learn only later
    /// whether they wrote it: its base pointer, kind, and a [`ColumnMark`]
    /// that marks it changed. Nothing is marked yet.
    ///
    /// # Safety
    ///
    /// The caller reads at most `len()` elements of the kind's size, writes
    /// only valid values of the kind, only when the query writes the
    /// component, and only while the world's structure stays as it is (no
    /// spawn, despawn, add or remove until it is done with the pointer and
    /// the mark).
    pub unsafe fn column_unmarked(
        &self,
        component: ComponentId,
        field: u16,
    ) -> Option<(*mut u8, FieldKind, ColumnMark)> {
        assert!(
            self.terms.reads.contains(&component),
            "the query doesn't declare this access"
        );
        let column = self.column(component, field)?;
        self.borrow(column, self.terms.writes.contains(&component));
        Some((
            self.column_base(column),
            self.archetype.columns[column].kind,
            ColumnMark {
                chunk: self.chunk,
                archetype: self.archetype,
                column,
                tick: self.tick,
            },
        ))
    }

    /// The raw column of a field, for script bindings: its base pointer and
    /// kind. A write marks the component changed.
    ///
    /// # Safety
    ///
    /// The caller reads at most `len()` elements of the kind's size, writes
    /// only valid values of the kind, and only when `write` is true.
    pub unsafe fn column_raw(
        &self,
        component: ComponentId,
        field: u16,
        write: bool,
    ) -> Option<(*mut u8, FieldKind)> {
        let allowed = if write {
            &self.terms.writes
        } else {
            &self.terms.reads
        };
        assert!(
            allowed.contains(&component),
            "the query doesn't declare this access"
        );
        let column = self.column(component, field)?;
        self.borrow(column, write);
        if write {
            self.chunk.mark_column(self.archetype, column, self.tick);
        }
        Some((
            self.column_base(column),
            self.archetype.columns[column].kind,
        ))
    }
}

#[derive(Clone, Copy)]
pub struct ColumnMark {
    chunk: *const Chunk,
    archetype: *const Archetype,
    column: usize,
    tick: u64,
}

// SAFETY: a mark only touches the chunk's atomic ticks.
unsafe impl Send for ColumnMark {}
unsafe impl Sync for ColumnMark {}

impl ColumnMark {
    /// # Safety
    ///
    /// The chunk still exists where it was (the world's structure hasn't
    /// changed since the mark was taken).
    pub unsafe fn mark(&self) {
        // SAFETY: the caller keeps the chunk and its archetype alive.
        unsafe { (*self.chunk).mark_column(&*self.archetype, self.column, self.tick) }
    }
}
