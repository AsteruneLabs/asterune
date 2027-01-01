use std::any::TypeId;
use std::sync::atomic::{AtomicU64, Ordering};

use glam::Vec3;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::archetype::{Archetype, ArchetypeId};
use crate::bundle::Bundle;
use crate::cell::Cell;
use crate::chunk::{Chunk, ChunkPool, copy_element, copy_untrusted};
use crate::component::{
    Component, ComponentId, Field, FieldKey, FieldKind, FieldType, Registry, SchemaError,
};
use crate::entity::{Entities, Entity, OwnerId};
use crate::events::EventStore;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TableId(pub u32);

pub(crate) struct Table {
    pub archetype: ArchetypeId,
    pub cell: Cell,
    pub owner: OwnerId,
    pub chunks: Vec<Chunk>,
    pub len: u32,
    pub edges: Vec<(ComponentId, bool, TableId)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TableKey {
    archetype: ArchetypeId,
    cell: Cell,
    owner: OwnerId,
}

#[derive(Clone, Copy)]
struct BundleInfo {
    archetype: ArchetypeId,
    starts: [u16; 12],
    spatial: Option<(usize, usize)>,
}

#[derive(Clone, Copy)]
struct Spatial {
    component: ComponentId,
    field: u16,
    size: f32,
}

struct Cursor {
    table: TableId,
    chunk: usize,
    room: u32,
    base: *mut u8,
}

#[derive(Clone, Debug)]
pub struct TableInfo {
    pub id: TableId,
    pub archetype: ArchetypeId,
    pub components: Vec<String>,
    pub cell: Cell,
    pub owner: OwnerId,
    pub len: usize,
    pub chunks: usize,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryReport {
    pub entities: usize,
    pub archetypes: usize,
    pub tables: usize,
    pub chunks: usize,
    pub spare_chunks: usize,
    pub chunk_bytes: usize,
    pub per_component: Vec<(String, usize)>,
    pub per_archetype: Vec<(Vec<String>, usize, usize)>,
    pub cells: usize,
}

static NEXT_WORLD: AtomicU64 = AtomicU64::new(1);

pub struct EntityWorld {
    pub(crate) id: u64,
    pub(crate) registry: Registry,
    pub(crate) entities: Entities,
    pub(crate) archetypes: Vec<Archetype>,
    archetype_index: FxHashMap<Box<[ComponentId]>, ArchetypeId>,
    pub(crate) tables: Vec<Table>,
    table_index: FxHashMap<TableKey, TableId>,
    owner_tables: FxHashMap<OwnerId, Vec<TableId>>,
    bundles: FxHashMap<TypeId, BundleInfo>,
    pool: ChunkPool,
    tick: AtomicU64,
    spatial: Option<Spatial>,
    last_maintain: u64,
    scratch: Vec<ComponentId>,
    moves: Vec<(Entity, Cell)>,
    move_slices: Vec<Vec<(Entity, Cell)>>,
    chunk_list: Vec<(u32, u32)>,
    pub(crate) events: EventStore,
    structure: u64,
}

// SAFETY: the raw chunk pointers are owned by the world. Shared access only
// reads, or writes through queries whose access the scheduler keeps apart.
unsafe impl Send for EntityWorld {}
// SAFETY: as above.
unsafe impl Sync for EntityWorld {}

impl Default for EntityWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for EntityWorld {
    fn drop(&mut self) {
        for table in &mut self.tables {
            let bytes = self.archetypes[table.archetype.0 as usize].chunk_bytes;
            for chunk in table.chunks.drain(..) {
                self.pool.give(chunk.ptr, bytes);
            }
        }
    }
}

impl EntityWorld {
    pub fn new() -> Self {
        let mut world = EntityWorld {
            id: NEXT_WORLD.fetch_add(1, Ordering::Relaxed),
            registry: Registry::default(),
            entities: Entities::default(),
            archetypes: Vec::new(),
            archetype_index: FxHashMap::default(),
            tables: Vec::new(),
            table_index: FxHashMap::default(),
            owner_tables: FxHashMap::default(),
            bundles: FxHashMap::default(),
            pool: ChunkPool::default(),
            tick: AtomicU64::new(1),
            spatial: None,
            last_maintain: 0,
            scratch: Vec::new(),
            moves: Vec::new(),
            move_slices: Vec::new(),
            chunk_list: Vec::new(),
            events: EventStore::default(),
            structure: 0,
        };
        world.archetype_for_sorted(&[]);
        world
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn register<C: Component>(&mut self) -> ComponentId {
        self.registry.register::<C>()
    }

    pub fn register_dynamic(
        &mut self,
        name: &str,
        fields: &[(String, FieldKind, Vec<String>)],
    ) -> Result<ComponentId, SchemaError> {
        self.registry.register_dynamic(name, fields)
    }

    pub fn component_id<C: Component>(&self) -> Option<ComponentId> {
        self.registry.id_of::<C>()
    }

    pub fn fits(&self, components: &[ComponentId]) -> bool {
        components
            .iter()
            .map(|&c| self.registry.info(c).fields.len())
            .sum::<usize>()
            <= crate::MAX_COLUMNS
    }

    pub fn fits_with(&self, entity: Entity, component: ComponentId) -> bool {
        let Some(meta) = self.entities.get(entity) else {
            return true;
        };
        self.add_fits(self.tables[meta.table as usize].archetype, component)
    }

    #[inline]
    fn add_fits(&self, from: ArchetypeId, component: ComponentId) -> bool {
        let archetype = &self.archetypes[from.0 as usize];
        archetype.edge(component, true).is_some()
            || archetype.contains(component)
            || archetype.columns.len() + self.registry.info(component).fields.len()
                <= crate::MAX_COLUMNS
    }

    pub fn field<C: Component, T: FieldType>(&mut self, key: FieldKey<C, T>) -> Field<T> {
        self.registry.field(key)
    }

    /// Splits tables by the spatial grid on `field` (normally
    /// `Transform.position`), in cells `size` metres wide. Set it before
    /// anything with that component exists.
    ///
    /// # Panics
    ///
    /// If an archetype with the component exists already.
    pub fn set_spatial(&mut self, field: Field<Vec3>, size: f32) {
        assert!(size > 0.0, "cells have a positive size");
        assert!(
            !self.archetypes.iter().any(|a| a.contains(field.component)),
            "the spatial field is set before anything has its component"
        );
        self.spatial = Some(Spatial {
            component: field.component,
            field: field.index,
            size,
        });
        self.bundles.clear();
    }

    pub fn cell_size(&self) -> f32 {
        self.spatial.map_or(0.0, |s| s.size)
    }

    pub fn spatial_component(&self) -> Option<ComponentId> {
        self.spatial.map(|s| s.component)
    }

    #[inline]
    fn cell_of(&self, position: Vec3) -> Cell {
        match self.spatial {
            Some(spatial) => Cell::of(position, spatial.size),
            None => Cell::NONE,
        }
    }

    pub fn change_tick(&self) -> u64 {
        self.tick.load(Ordering::Relaxed)
    }

    pub fn next_tick(&self) -> u64 {
        self.tick.fetch_add(1, Ordering::Relaxed) + 1
    }

    #[inline]
    fn structural_tick(&mut self) -> u64 {
        let tick = self.tick.get_mut();
        *tick += 1;
        *tick
    }

    fn archetype_for_sorted(&mut self, ids: &[ComponentId]) -> ArchetypeId {
        if let Some(&id) = self.archetype_index.get(ids) {
            return id;
        }
        let id = ArchetypeId(self.archetypes.len() as u32);
        let spatial = self.spatial.map(|s| (s.component, s.field));
        self.archetypes
            .push(Archetype::new(id, ids.into(), &self.registry, spatial));
        self.archetype_index.insert(ids.into(), id);
        id
    }

    fn archetype_edge(
        &mut self,
        from: ArchetypeId,
        component: ComponentId,
        add: bool,
    ) -> ArchetypeId {
        if let Some(to) = self.archetypes[from.0 as usize].edge(component, add) {
            return to;
        }
        let mut ids = std::mem::take(&mut self.scratch);
        ids.clear();
        ids.extend_from_slice(&self.archetypes[from.0 as usize].components);
        if add {
            let at = ids.binary_search(&component).unwrap_err();
            ids.insert(at, component);
        } else {
            ids.retain(|&c| c != component);
        }
        let to = self.archetype_for_sorted(&ids);
        self.scratch = ids;
        let archetype = &mut self.archetypes[from.0 as usize];
        if add {
            archetype.add_edges.push((component, to));
        } else {
            archetype.remove_edges.push((component, to));
        }
        to
    }

    fn table_for(&mut self, archetype: ArchetypeId, cell: Cell, owner: OwnerId) -> TableId {
        let key = TableKey {
            archetype,
            cell,
            owner,
        };
        if let Some(&id) = self.table_index.get(&key) {
            return id;
        }
        let id = TableId(u32::try_from(self.tables.len()).expect("fewer than 2^32 tables"));
        self.tables.push(Table {
            archetype,
            cell,
            owner,
            chunks: Vec::new(),
            len: 0,
            edges: Vec::new(),
        });
        self.table_index.insert(key, id);
        self.archetypes[archetype.0 as usize].tables.push(id);
        self.owner_tables.entry(owner).or_default().push(id);
        id
    }

    fn bundle_info<B: Bundle>(&mut self) -> BundleInfo {
        if let Some(info) = self.bundles.get(&TypeId::of::<B>()) {
            return *info;
        }
        let mut ids = Vec::new();
        B::component_ids(&mut self.registry, &mut ids);
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "a bundle has each component once");
        let archetype = self.archetype_for_sorted(&sorted);
        let a = &self.archetypes[archetype.0 as usize];
        let mut starts = [0u16; 12];
        for (k, id) in ids.iter().enumerate() {
            starts[k] = a.starts[a.component_index(*id).expect("in its archetype")];
        }
        let spatial = self.spatial.and_then(|s| {
            let k = ids.iter().position(|&id| id == s.component)?;
            Some((
                k,
                self.registry.info(s.component).fields[s.field as usize].offset,
            ))
        });
        let info = BundleInfo {
            archetype,
            starts,
            spatial,
        };
        self.bundles.insert(TypeId::of::<B>(), info);
        info
    }

    fn cursor(&mut self, table: TableId, tick: u64) -> Cursor {
        let t = &mut self.tables[table.0 as usize];
        let archetype = &self.archetypes[t.archetype.0 as usize];
        if t.chunks.last().is_none_or(|c| c.len == archetype.capacity) {
            let ptr = self.pool.take(archetype.chunk_bytes);
            let chunk = Chunk { ptr, len: 0 };
            chunk.clear_ticks(archetype);
            chunk.mark_all(archetype, tick);
            t.chunks.push(chunk);
        }
        let index = t.chunks.len() - 1;
        let chunk = &t.chunks[index];
        Cursor {
            table,
            chunk: index,
            room: archetype.capacity - chunk.len,
            base: chunk.ptr.as_ptr(),
        }
    }

    #[inline]
    fn commit(&mut self, cursor: &mut Cursor, entity: Option<Entity>) -> (Entity, u32) {
        self.structure += 1;
        let t = &mut self.tables[cursor.table.0 as usize];
        let archetype = &self.archetypes[t.archetype.0 as usize];
        let chunk = &mut t.chunks[cursor.chunk];
        let slot = chunk.len as usize;
        let row = t.len;
        let entity = match entity {
            Some(entity) => {
                self.entities
                    .set_location(entity.index, cursor.table.0, row);
                entity
            }
            None => self.entities.allocate(cursor.table.0, row),
        };
        // SAFETY: `slot` is below the capacity (the cursor had room).
        unsafe { chunk.entities_ptr(archetype).add(slot).write(entity) };
        chunk.len += 1;
        t.len += 1;
        cursor.room -= 1;
        (entity, slot as u32)
    }

    #[inline]
    fn slot_of(&self, cursor: &Cursor) -> usize {
        self.tables[cursor.table.0 as usize].chunks[cursor.chunk].len as usize
    }

    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> Entity {
        self.spawn_owned(OwnerId::NONE, bundle)
    }

    pub fn spawn_owned<B: Bundle>(&mut self, owner: OwnerId, bundle: B) -> Entity {
        let info = self.bundle_info::<B>();
        let cell = self.bundle_cell(&info, &bundle);
        let table = self.table_for(info.archetype, cell, owner);
        let tick = self.structural_tick();
        let mut cursor = self.cursor(table, tick);
        let slot = self.slot_of(&cursor);
        let offsets = &self.archetypes[info.archetype.0 as usize].offsets;
        // SAFETY: the cursor's chunk is this bundle's archetype's.
        unsafe { bundle.write(cursor.base, offsets, &info.starts, slot) };
        let (entity, _) = self.commit(&mut cursor, None);
        self.mark_cursor_chunk(&cursor, tick);
        entity
    }

    #[inline]
    fn bundle_cell<B: Bundle>(&self, info: &BundleInfo, bundle: &B) -> Cell {
        match info.spatial {
            Some((k, offset)) => {
                // SAFETY: the offset is the spatial `Vec3` field's in element `k`.
                let position = unsafe {
                    bundle
                        .element_ptr(k, offset)
                        .cast::<Vec3>()
                        .read_unaligned()
                };
                self.cell_of(position)
            }
            None => Cell::NONE,
        }
    }

    pub fn spawn_batch<B: Bundle, I: IntoIterator<Item = B>>(
        &mut self,
        owner: OwnerId,
        bundles: I,
        mut out: Option<&mut Vec<Entity>>,
    ) -> usize {
        let info = self.bundle_info::<B>();
        let bundles = bundles.into_iter();
        let (lower, _) = bundles.size_hint();
        self.entities.reserve(lower);
        if let Some(out) = out.as_deref_mut() {
            out.reserve(lower);
        }
        let tick = self.structural_tick();
        self.structure += 1;
        let mut count = 0;
        let mut cursor: Option<Cursor> = None;
        let mut cell = Cell::NONE;
        for bundle in bundles {
            let bundle_cell = if info.spatial.is_some() {
                self.bundle_cell(&info, &bundle)
            } else {
                Cell::NONE
            };
            if cursor
                .as_ref()
                .is_none_or(|c| c.room == 0 || bundle_cell != cell)
            {
                if let Some(c) = &cursor {
                    self.mark_cursor_chunk(c, tick);
                }
                cell = bundle_cell;
                let table = self.table_for(info.archetype, cell, owner);
                cursor = Some(self.cursor(table, tick));
            }
            let c = cursor.as_mut().expect("a cursor");
            let t = &mut self.tables[c.table.0 as usize];
            let archetype = &self.archetypes[t.archetype.0 as usize];
            let chunk = &mut t.chunks[c.chunk];
            let slot = chunk.len as usize;
            // SAFETY: the cursor has room, and its columns are this bundle's
            // archetype's.
            unsafe { bundle.write(c.base, &archetype.offsets, &info.starts, slot) };
            let entity = self.entities.allocate(c.table.0, t.len);
            // SAFETY: `slot` is below the capacity.
            unsafe { chunk.entities_ptr(archetype).add(slot).write(entity) };
            chunk.len += 1;
            t.len += 1;
            c.room -= 1;
            count += 1;
            if let Some(out) = out.as_deref_mut() {
                out.push(entity);
            }
        }
        if let Some(c) = &cursor {
            self.mark_cursor_chunk(c, tick);
        }
        count
    }

    fn mark_cursor_chunk(&self, cursor: &Cursor, tick: u64) {
        let t = &self.tables[cursor.table.0 as usize];
        t.chunks[cursor.chunk].mark_all(&self.archetypes[t.archetype.0 as usize], tick);
    }

    pub fn spawn_dynamic(&mut self, owner: OwnerId, components: &[(ComponentId, &[u8])]) -> Entity {
        let mut ids = std::mem::take(&mut self.scratch);
        ids.clear();
        ids.extend(components.iter().map(|(id, _)| *id));
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), components.len(), "each component once");
        let archetype = self.archetype_for_sorted(&ids);
        self.scratch = ids;
        let cell = self.spatial.map_or(Cell::NONE, |s| {
            components
                .iter()
                .find(|(id, _)| *id == s.component)
                .map_or(Cell::NONE, |(_, bytes)| {
                    let offset = self.registry.info(s.component).fields[s.field as usize].offset;
                    // SAFETY: bounds-checked slice of a Vec3's bytes.
                    let position = unsafe {
                        bytes[offset..offset + 12]
                            .as_ptr()
                            .cast::<Vec3>()
                            .read_unaligned()
                    };
                    self.cell_of(position)
                })
        });
        let table = self.table_for(archetype, cell, owner);
        let tick = self.structural_tick();
        let mut cursor = self.cursor(table, tick);
        let slot = self.slot_of(&cursor);
        let a = &self.archetypes[archetype.0 as usize];
        for (id, bytes) in components {
            let info = self.registry.info(*id);
            assert!(
                bytes.len() >= info.size,
                "{} takes {} bytes",
                info.name,
                info.size
            );
            let index = a.component_index(*id).expect("in its archetype");
            for (field, column) in info.fields.iter().zip(a.component_columns(index)) {
                let size = field.kind.size();
                // SAFETY: the column has room for `slot`; the source range is
                // inside `bytes`.
                unsafe {
                    copy_untrusted(
                        field.kind,
                        bytes[field.offset..field.offset + size].as_ptr(),
                        cursor.base.add(a.offsets[column] as usize + slot * size),
                        size,
                    )
                };
            }
        }
        let (entity, _) = self.commit(&mut cursor, None);
        self.mark_cursor_chunk(&cursor, tick);
        entity
    }

    pub fn despawn(&mut self, entity: Entity) -> bool {
        let Some(meta) = self.entities.get(entity).copied() else {
            return false;
        };
        let tick = self.structural_tick();
        self.remove_row(meta.table, meta.row, tick);
        self.entities.free(entity.index);
        true
    }

    pub fn despawn_owner(&mut self, owner: OwnerId) -> usize {
        self.structure += 1;
        let Some(tables) = self.owner_tables.get(&owner) else {
            return 0;
        };
        let mut count = 0;
        for &table in tables {
            let t = &mut self.tables[table.0 as usize];
            let archetype = &self.archetypes[t.archetype.0 as usize];
            for chunk in t.chunks.drain(..) {
                for entity in chunk.entities(archetype) {
                    self.entities.free(entity.index);
                }
                count += chunk.len as usize;
                self.pool.give(chunk.ptr, archetype.chunk_bytes);
            }
            t.len = 0;
        }
        count
    }

    pub fn clear(&mut self) {
        self.structure += 1;
        let owners: Vec<OwnerId> = self.owner_tables.keys().copied().collect();
        for owner in owners {
            self.despawn_owner(owner);
        }
    }

    fn remove_row(&mut self, table: u32, row: u32, tick: u64) {
        self.structure += 1;
        let t = &mut self.tables[table as usize];
        let archetype = &self.archetypes[t.archetype.0 as usize];
        let capacity = archetype.capacity;
        let last = t.len - 1;
        let (chunk, slot) = ((row / capacity) as usize, (row % capacity) as usize);
        let (last_chunk, last_slot) = ((last / capacity) as usize, (last % capacity) as usize);
        if row != last {
            let src = t.chunks[last_chunk].ptr.as_ptr();
            let dst = t.chunks[chunk].ptr.as_ptr();
            for column in archetype.columns.iter() {
                let size = column.size as usize;
                // SAFETY: both rows exist, and are different rows.
                unsafe {
                    copy_element(
                        src.add(column.offset as usize + last_slot * size),
                        dst.add(column.offset as usize + slot * size),
                        size,
                    )
                };
            }
            // SAFETY: as above.
            let moved = unsafe {
                let moved = *t.chunks[last_chunk].entities_ptr(archetype).add(last_slot);
                t.chunks[chunk]
                    .entities_ptr(archetype)
                    .add(slot)
                    .write(moved);
                moved
            };
            self.entities.set_location(moved.index, table, row);
            t.chunks[chunk].mark_all(archetype, tick);
        }
        t.len -= 1;
        let tail = &mut t.chunks[last_chunk];
        tail.len -= 1;
        if tail.len == 0 {
            let tail = t.chunks.pop().expect("the last chunk");
            self.pool.give(tail.ptr, archetype.chunk_bytes);
        } else {
            tail.mark_all(archetype, tick);
        }
    }

    fn move_row(
        &mut self,
        entity: Entity,
        table: u32,
        row: u32,
        to: TableId,
        fill: impl FnOnce(&Archetype, *mut u8, usize),
    ) {
        let tick = self.structural_tick();
        let mut cursor = self.cursor(to, tick);
        let slot = self.slot_of(&cursor);
        {
            let src_table = &self.tables[table as usize];
            let src = &self.archetypes[src_table.archetype.0 as usize];
            let dst = &self.archetypes[self.tables[to.0 as usize].archetype.0 as usize];
            let capacity = src.capacity;
            let src_chunk = &src_table.chunks[(row / capacity) as usize];
            let src_slot = (row % capacity) as usize;
            for column in dst.columns.iter() {
                if let Some(from) = src.column_index(column.component, column.field) {
                    let size = column.size as usize;
                    // SAFETY: the row exists in the source; the cursor has
                    // room in the destination.
                    unsafe {
                        copy_element(
                            src_chunk.column_ptr(src, from).add(src_slot * size),
                            cursor.base.add(column.offset as usize + slot * size),
                            size,
                        )
                    };
                }
            }
            fill(dst, cursor.base, slot);
        }
        self.commit(&mut cursor, Some(entity));
        self.mark_cursor_chunk(&cursor, tick);
        debug_assert_ne!(to.0, table, "a move goes to another table");
        self.remove_row(table, row, tick);
    }

    pub fn contains(&self, entity: Entity) -> bool {
        self.entities.get(entity).is_some()
    }

    pub fn structure_revision(&self) -> u64 {
        self.structure
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn len(&self) -> usize {
        self.entities.alive()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn location(&self, entity: Entity) -> Option<(&Table, &Archetype, &Chunk, usize)> {
        let meta = self.entities.get(entity)?;
        let table = &self.tables[meta.table as usize];
        let archetype = &self.archetypes[table.archetype.0 as usize];
        let chunk = &table.chunks[(meta.row / archetype.capacity) as usize];
        Some((
            table,
            archetype,
            chunk,
            (meta.row % archetype.capacity) as usize,
        ))
    }

    pub fn has<C: Component>(&self, entity: Entity) -> bool {
        let Some(id) = self.registry.id_of::<C>() else {
            return false;
        };
        self.has_id(entity, id)
    }

    pub fn has_id(&self, entity: Entity, component: ComponentId) -> bool {
        self.location(entity)
            .is_some_and(|(_, a, _, _)| a.contains(component))
    }

    pub fn owner_of(&self, entity: Entity) -> Option<OwnerId> {
        self.location(entity).map(|(t, _, _, _)| t.owner)
    }

    pub fn cell_of_entity(&self, entity: Entity) -> Option<Cell> {
        self.location(entity).map(|(t, _, _, _)| t.cell)
    }

    pub fn components_of(&self, entity: Entity) -> Option<&[ComponentId]> {
        self.location(entity).map(|(_, a, _, _)| a.components())
    }

    pub fn get<C: Component>(&self, entity: Entity) -> Option<C> {
        let id = self.registry.id_of::<C>()?;
        let (_, archetype, chunk, slot) = self.location(entity)?;
        let index = archetype.component_index(id)?;
        let columns = archetype.component_columns(index);
        // SAFETY: C's columns, in field order; the row is written.
        Some(unsafe { C::read_columns(chunk.ptr.as_ptr(), &archetype.offsets[columns], slot) })
    }

    pub fn set<C: Component>(&mut self, entity: Entity, value: C) -> bool {
        let Some(id) = self.registry.id_of::<C>() else {
            return false;
        };
        let tick = self.next_tick();
        let Some((_, archetype, chunk, slot)) = self.location(entity) else {
            return false;
        };
        let Some(index) = archetype.component_index(id) else {
            return false;
        };
        let columns = archetype.component_columns(index);
        // SAFETY: as for `get`. `&mut self` means nothing else reads it.
        unsafe { value.write_columns(chunk.ptr.as_ptr(), &archetype.offsets[columns], slot) };
        chunk.mark(archetype, index, tick);
        true
    }

    pub fn insert<C: Component>(&mut self, entity: Entity, value: C) -> bool {
        let id = self.registry.register::<C>();
        let Some(meta) = self.entities.get(entity).copied() else {
            return false;
        };
        let from = self.tables[meta.table as usize].archetype;
        if self.archetypes[from.0 as usize].contains(id) {
            return self.set(entity, value);
        }
        let spatial = self.spatial.is_some_and(|s| s.component == id);
        if !spatial
            && let Some(&(_, _, table)) = self.tables[meta.table as usize]
                .edges
                .iter()
                .find(|(c, add, _)| *c == id && *add)
        {
            self.insert_into(entity, meta.table, meta.row, table, id, value);
            return true;
        }
        if !self.add_fits(from, id) {
            return false;
        }
        let to = self.archetype_edge(from, id, true);
        let (cell, owner) = {
            let t = &self.tables[meta.table as usize];
            let cell = match self.spatial {
                Some(s) if s.component == id => {
                    let offset = self.registry.info(id).fields[s.field as usize].offset;
                    // SAFETY: the offset of C's `Vec3` spatial field.
                    let position = unsafe {
                        (&value as *const C)
                            .cast::<u8>()
                            .add(offset)
                            .cast::<Vec3>()
                            .read_unaligned()
                    };
                    self.cell_of(position)
                }
                _ => t.cell,
            };
            (cell, t.owner)
        };
        let table = self.table_for(to, cell, owner);
        if !spatial {
            self.tables[meta.table as usize]
                .edges
                .push((id, true, table));
        }
        self.insert_into(entity, meta.table, meta.row, table, id, value);
        true
    }

    pub fn insert_dynamic(&mut self, entity: Entity, id: ComponentId, bytes: &[u8]) -> bool {
        let Some(meta) = self.entities.get(entity).copied() else {
            return false;
        };
        let info = self.registry.info(id).clone();
        assert!(
            bytes.len() >= info.size,
            "{} takes {} bytes",
            info.name,
            info.size
        );
        let from = self.tables[meta.table as usize].archetype;
        if self.archetypes[from.0 as usize].contains(id) {
            for (index, field) in info.fields.iter().enumerate() {
                let size = field.kind.size();
                self.write_field_raw(
                    entity,
                    id,
                    index as u16,
                    &bytes[field.offset..field.offset + size],
                );
            }
            return true;
        }
        if !self.add_fits(from, id) {
            return false;
        }
        let to = self.archetype_edge(from, id, true);
        let (cell, owner) = {
            let t = &self.tables[meta.table as usize];
            let cell = match self.spatial {
                Some(s) if s.component == id => {
                    let offset = info.fields[s.field as usize].offset;
                    // SAFETY: the bounds-checked bytes of a `Vec3` field.
                    let position = unsafe {
                        bytes[offset..offset + 12]
                            .as_ptr()
                            .cast::<Vec3>()
                            .read_unaligned()
                    };
                    self.cell_of(position)
                }
                _ => t.cell,
            };
            (cell, t.owner)
        };
        let table = self.table_for(to, cell, owner);
        self.move_row(
            entity,
            meta.table,
            meta.row,
            table,
            |archetype, base, slot| {
                let index = archetype.component_index(id).expect("the new component");
                for (field, column) in info.fields.iter().zip(archetype.component_columns(index)) {
                    let size = field.kind.size();
                    // SAFETY: the column has room for `slot`; the source range is
                    // inside `bytes`.
                    unsafe {
                        copy_untrusted(
                            field.kind,
                            bytes[field.offset..field.offset + size].as_ptr(),
                            base.add(archetype.offsets[column] as usize + slot * size),
                            size,
                        )
                    };
                }
            },
        );
        true
    }

    fn insert_into<C: Component>(
        &mut self,
        entity: Entity,
        from: u32,
        row: u32,
        to: TableId,
        id: ComponentId,
        value: C,
    ) {
        self.move_row(entity, from, row, to, |archetype, base, slot| {
            let index = archetype.component_index(id).expect("the new component");
            let columns = archetype.component_columns(index);
            // SAFETY: C's columns in the destination, with room for `slot`.
            unsafe { value.write_columns(base, &archetype.offsets[columns], slot) };
        });
    }

    pub fn remove<C: Component>(&mut self, entity: Entity) -> bool {
        match self.registry.id_of::<C>() {
            Some(id) => self.remove_id(entity, id),
            None => false,
        }
    }

    pub fn remove_id(&mut self, entity: Entity, component: ComponentId) -> bool {
        let Some(meta) = self.entities.get(entity).copied() else {
            return false;
        };
        let from = self.tables[meta.table as usize].archetype;
        if !self.archetypes[from.0 as usize].contains(component) {
            return false;
        }
        if let Some(&(_, _, table)) = self.tables[meta.table as usize]
            .edges
            .iter()
            .find(|(c, add, _)| *c == component && !*add)
        {
            self.move_row(entity, meta.table, meta.row, table, |_, _, _| {});
            return true;
        }
        let to = self.archetype_edge(from, component, false);
        let t = &self.tables[meta.table as usize];
        let cell = if self.spatial.is_some_and(|s| s.component == component) {
            Cell::NONE
        } else {
            t.cell
        };
        let owner = t.owner;
        let table = self.table_for(to, cell, owner);
        self.tables[meta.table as usize]
            .edges
            .push((component, false, table));
        self.move_row(entity, meta.table, meta.row, table, |_, _, _| {});
        true
    }

    pub fn read_field_raw(
        &self,
        entity: Entity,
        component: ComponentId,
        field: u16,
        out: &mut [u8],
    ) -> bool {
        let Some((_, archetype, chunk, slot)) = self.location(entity) else {
            return false;
        };
        let Some(column) = archetype.column_index(component, field) else {
            return false;
        };
        let size = archetype.columns[column].size as usize;
        assert!(out.len() >= size);
        // SAFETY: the row exists; `out` is big enough.
        unsafe {
            copy_element(
                chunk.column_ptr(archetype, column).add(slot * size),
                out.as_mut_ptr(),
                size,
            )
        };
        true
    }

    pub fn write_field_raw(
        &mut self,
        entity: Entity,
        component: ComponentId,
        field: u16,
        bytes: &[u8],
    ) -> bool {
        let tick = self.next_tick();
        let Some((_, archetype, chunk, slot)) = self.location(entity) else {
            return false;
        };
        let Some(column) = archetype.column_index(component, field) else {
            return false;
        };
        let size = archetype.columns[column].size as usize;
        assert!(bytes.len() >= size);
        // SAFETY: as above; `&mut self` means nothing else reads it.
        unsafe {
            copy_untrusted(
                archetype.columns[column].kind,
                bytes.as_ptr(),
                chunk.column_ptr(archetype, column).add(slot * size),
                size,
            )
        };
        chunk.mark_column(archetype, column, tick);
        true
    }

    pub fn owner_len(&self, owner: OwnerId) -> usize {
        self.owner_tables.get(&owner).map_or(0, |tables| {
            tables
                .iter()
                .map(|t| self.tables[t.0 as usize].len as usize)
                .sum()
        })
    }

    pub fn owners(&self) -> impl Iterator<Item = (OwnerId, usize)> + '_ {
        self.owner_tables
            .keys()
            .map(|&owner| (owner, self.owner_len(owner)))
            .filter(|(_, n)| *n > 0)
    }

    pub fn owner_tables(&self, owner: OwnerId) -> &[TableId] {
        self.owner_tables.get(&owner).map_or(&[], Vec::as_slice)
    }

    pub fn table_info(&self, id: TableId) -> TableInfo {
        let t = &self.tables[id.0 as usize];
        let archetype = &self.archetypes[t.archetype.0 as usize];
        TableInfo {
            id,
            archetype: t.archetype,
            components: archetype
                .components
                .iter()
                .map(|&c| self.registry.info(c).name.clone())
                .collect(),
            cell: t.cell,
            owner: t.owner,
            len: t.len as usize,
            chunks: t.chunks.len(),
        }
    }

    pub fn tables(&self) -> impl Iterator<Item = TableInfo> + '_ {
        (0..self.tables.len()).map(|i| self.table_info(TableId(i as u32)))
    }

    pub fn archetypes(&self) -> &[Archetype] {
        &self.archetypes
    }

    pub fn maintain(&mut self) -> usize {
        let Some(spatial) = self.spatial else {
            return 0;
        };
        let since = self.last_maintain;
        let now = self.tick.load(Ordering::Relaxed);
        self.last_maintain = now;
        let mut list = std::mem::take(&mut self.chunk_list);
        list.clear();
        let mut rows = 0usize;
        for (index, table) in self.tables.iter().enumerate() {
            if table.len == 0 {
                continue;
            }
            let archetype = &self.archetypes[table.archetype.0 as usize];
            if archetype.spatial.is_none() {
                continue;
            }
            let component = archetype
                .component_index(spatial.component)
                .expect("has the spatial component");
            for (c, chunk) in table.chunks.iter().enumerate() {
                if chunk.tick(component).load(Ordering::Relaxed) > since {
                    list.push((index as u32, c as u32));
                    rows += chunk.len as usize;
                }
            }
        }
        let mut moves = std::mem::take(&mut self.moves);
        moves.clear();
        let mut buffers = std::mem::take(&mut self.move_slices);
        let world: &EntityWorld = self;
        let scan = |&(table, chunk): &(u32, u32), out: &mut Vec<(Entity, Cell)>| {
            let t = &world.tables[table as usize];
            let archetype = &world.archetypes[t.archetype.0 as usize];
            let chunk = &t.chunks[chunk as usize];
            let column = archetype.spatial.expect("spatial") as usize;
            // SAFETY: the spatial column holds `Vec3`s; `len` are written.
            let positions = unsafe {
                std::slice::from_raw_parts(
                    chunk.column_ptr(archetype, column).cast::<Vec3>(),
                    chunk.len as usize,
                )
            };
            let entities = chunk.entities(archetype);
            let table_cell = t.cell;
            if !table_cell.is_none() {
                let (min, max) = table_cell.bounds(spatial.size);
                for (position, entity) in positions.iter().zip(entities) {
                    let inside = (position.x >= min.x)
                        & (position.x < max.x)
                        & (position.z >= min.y)
                        & (position.z < max.y);
                    if !inside {
                        let cell = Cell::of(*position, spatial.size);
                        if cell != table_cell {
                            out.push((*entity, cell));
                        }
                    }
                }
            } else {
                for (position, entity) in positions.iter().zip(entities) {
                    let cell = Cell::of(*position, spatial.size);
                    if cell != table_cell {
                        out.push((*entity, cell));
                    }
                }
            }
        };
        if rows < 32 * 1024 {
            for item in &list {
                scan(item, &mut moves);
            }
        } else {
            let slices = (rayon::current_num_threads() * 4).min(list.len()).max(1);
            let per = list.len().div_ceil(slices);
            buffers.resize_with(slices, Vec::new);
            list.par_chunks(per)
                .zip(buffers.par_iter_mut())
                .for_each(|(items, out)| {
                    out.clear();
                    for item in items {
                        scan(item, out);
                    }
                });
            for buffer in &buffers {
                moves.extend_from_slice(buffer);
            }
        }
        self.move_slices = buffers;
        self.chunk_list = list;
        let moved = moves.len();
        for &(entity, cell) in moves.iter().rev() {
            let Some(meta) = self.entities.get(entity).copied() else {
                continue;
            };
            let t = &self.tables[meta.table as usize];
            if t.cell == cell {
                continue;
            }
            let (archetype, owner) = (t.archetype, t.owner);
            let to = self.table_for(archetype, cell, owner);
            self.move_row(entity, meta.table, meta.row, to, |_, _, _| {});
        }
        self.last_maintain = self.tick.load(Ordering::Relaxed);
        self.moves = moves;
        moved
    }

    pub fn trim(&mut self) {
        self.pool.trim();
    }

    pub fn memory(&self) -> MemoryReport {
        let mut report = MemoryReport {
            entities: self.len(),
            archetypes: self.archetypes.len(),
            tables: self.tables.iter().filter(|t| t.len > 0).count(),
            spare_chunks: self.pool.spare(),
            ..MemoryReport::default()
        };
        let mut per_component = vec![0usize; self.registry.len()];
        let mut cells = rustc_hash::FxHashSet::default();
        for archetype in &self.archetypes {
            let mut entities = 0;
            let mut chunks = 0;
            for &t in &archetype.tables {
                let table = &self.tables[t.0 as usize];
                entities += table.len as usize;
                chunks += table.chunks.len();
                if table.len > 0 && !table.cell.is_none() {
                    cells.insert(table.cell);
                }
            }
            if entities == 0 {
                continue;
            }
            report.chunks += chunks;
            report.chunk_bytes += chunks * archetype.chunk_bytes;
            for column in archetype.columns.iter() {
                per_component[column.component.index()] += column.size as usize * entities;
            }
            report.per_archetype.push((
                archetype
                    .components
                    .iter()
                    .map(|&c| self.registry.info(c).name.clone())
                    .collect(),
                entities,
                chunks,
            ));
        }
        report.per_component = per_component
            .into_iter()
            .enumerate()
            .filter(|(_, bytes)| *bytes > 0)
            .map(|(i, bytes)| (self.registry.infos()[i].name.clone(), bytes))
            .collect();
        report.cells = cells.len();
        report
    }

    pub fn iter_entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.tables.iter().flat_map(move |t| {
            let archetype = &self.archetypes[t.archetype.0 as usize];
            t.chunks
                .iter()
                .flat_map(move |c| c.entities(archetype).iter().copied())
        })
    }

    pub(crate) fn append_rows(
        &mut self,
        table: TableId,
        count: usize,
        mut fill: impl FnMut(&Archetype, *mut u8, usize, usize, usize),
    ) {
        let tick = self.structural_tick();
        self.structure += 1;
        self.entities.reserve(count);
        let mut done = 0;
        while done < count {
            let cursor = self.cursor(table, tick);
            let t = &mut self.tables[table.0 as usize];
            let archetype = &self.archetypes[t.archetype.0 as usize];
            let chunk = &mut t.chunks[cursor.chunk];
            let slot = chunk.len as usize;
            let n = (cursor.room as usize).min(count - done);
            fill(archetype, cursor.base, slot, n, done);
            let entities_ptr = chunk.entities_ptr(archetype);
            for i in 0..n {
                let entity = self.entities.allocate(table.0, t.len + i as u32);
                // SAFETY: below the capacity.
                unsafe { entities_ptr.add(slot + i).write(entity) };
            }
            chunk.len += n as u32;
            t.len += n as u32;
            chunk.mark_all(archetype, tick);
            done += n;
        }
    }

    pub(crate) fn table_for_components(
        &mut self,
        sorted: &[ComponentId],
        cell: Cell,
        owner: OwnerId,
    ) -> TableId {
        let archetype = self.archetype_for_sorted(sorted);
        self.table_for(archetype, cell, owner)
    }

    pub(crate) fn cell_for(&self, position: Vec3) -> Cell {
        self.cell_of(position)
    }

    pub(crate) fn spatial_field(&self) -> Option<(ComponentId, u16)> {
        self.spatial.map(|s| (s.component, s.field))
    }
}
