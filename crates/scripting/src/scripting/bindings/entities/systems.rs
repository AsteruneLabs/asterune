use asterune_platform::time::Instant;
use std::sync::Arc;

use asterune_entities::{ColumnMark, CommandBuffer, ComponentId, Entity, FieldKind, QueryState};
use mlua::{Function, Lua, MultiValue, Table, ThreadStatus, UserData, UserDataMethods, Value};
use parking_lot::Mutex;

use super::values::component_id;
use crate::instance::InstanceId;
use crate::scripting::components::values::lua_type_name;
use crate::scripting::context::{Ctx, VmThread};
use crate::scripting::parallel::groups::inherit_group;
use crate::scripting::script_identity::inherit_identity;
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::transform::LuaTransform;
use crate::system_phase::SystemPhase;

#[derive(Default)]
pub(crate) struct EntityScripts {
    pub(crate) systems: Vec<ScriptSystem>,
    pub(crate) running: u32,
    pub(crate) deferred: CommandBuffer,
    pub(crate) streams: rustc_hash::FxHashMap<String, crate::scripting::signals::Hub>,
    pub(crate) pending: Vec<(crate::scripting::signals::Hub, Value, mlua::WeakLua)>,
    pub(crate) frame_events: rustc_hash::FxHashMap<String, Vec<(Value, mlua::WeakLua)>>,
    parallel: Vec<ScriptSystem>,
    counters: rustc_hash::FxHashMap<String, Arc<std::sync::atomic::AtomicUsize>>,
}

// SAFETY: the systems' raw chunk pointers are only used on the thread that
// runs them, between gathering and the end of the run.
unsafe impl Send for EntityScripts {}

#[derive(Clone, Default)]
pub(crate) struct QuerySpec {
    pub(crate) components: Vec<Value>,
    pub(crate) writes: Vec<Value>,
    pub(crate) with: Vec<Value>,
    pub(crate) without: Vec<Value>,
}

pub(crate) struct Slot {
    pub(crate) component: ComponentId,
    pub(crate) field: u16,
    pub(crate) kind: FieldKind,
    pub(crate) write: bool,
    pub(crate) label: String,
    pub(crate) name: String,
    pub(crate) table: usize,
}

#[derive(Clone, Copy)]
struct Record {
    count: usize,
    entities: *const Entity,
    first: usize,
}

pub(crate) struct Cursor {
    slots: Arc<[Slot]>,
    records: Vec<Record>,
    columns: Vec<(*mut u8, Option<ColumnMark>)>,
    at: usize,
    structure: u64,
    filled: Vec<usize>,
    entities_filled: bool,
    tables: Vec<Option<Table>>,
    entities_table: Option<Table>,
    component_tables: Vec<Table>,
    chunk: Option<Table>,
    pub(crate) rows: u64,
    pub(crate) despawns: Vec<Entity>,
    shared_next: Option<Arc<std::sync::atomic::AtomicUsize>>,
    dt: f32,
    count_key: Option<mlua::String>,
}

// SAFETY: as for `EntityScripts`.
unsafe impl Send for Cursor {}

impl Cursor {
    fn record(&self) -> Option<Record> {
        self.at
            .checked_sub(1)
            .and_then(|i| self.records.get(i))
            .copied()
    }

    pub(crate) fn entity(&self, i: usize) -> Option<Entity> {
        let record = self.record()?;
        (1..=record.count).contains(&i).then(|| {
            // SAFETY: `i - 1 < count`, within the chunk's written rows.
            unsafe { *record.entities.add(i - 1) }
        })
    }
}

pub(crate) struct ScriptSystem {
    pub(crate) name: String,
    pub(crate) phase: SystemPhase,
    pub(crate) owner: InstanceId,
    pub(crate) group: Option<InstanceId>,
    spec: QuerySpec,
    query: Option<(u64, QueryState)>,
    reads: Vec<String>,
    writes: Vec<String>,
    cursor: Arc<Mutex<Cursor>>,
    vm: mlua::WeakLua,
    run: Function,
    driver: Function,
    thread: Option<VmThread>,
    outcome: Option<String>,
    pub(crate) ms: f32,
    pub(crate) failed: bool,
}

// SAFETY: as for `EntityScripts`; the Astra values belong to the VM that
// registered the system and are used on the thread running it.
unsafe impl Send for ScriptSystem {}

fn resolve(
    lua: &Lua,
    ctx: &Ctx,
    spec: &QuerySpec,
) -> mlua::Result<(u64, QueryState, Vec<Slot>, Vec<String>, Vec<String>)> {
    let mut world = ctx.world.borrow_mut();
    let (entities, arena) = world.entities_with_instances();
    let _ = lua;
    let mut components = Vec::with_capacity(spec.components.len());
    for value in &spec.components {
        components.push(component_id(value, entities, arena, "query")?);
    }
    let mut writes = Vec::with_capacity(spec.writes.len());
    for value in &spec.writes {
        let id = component_id(value, entities, arena, "writes")?;
        if !components.contains(&id) {
            let name = entities.world().registry().info(id).name.clone();
            return Err(mlua::Error::runtime(format!(
                "writes names {name}, which the query doesn't list: list it in :query(...) too"
            )));
        }
        writes.push(id);
    }
    let mut with = Vec::new();
    for value in &spec.with {
        with.push(component_id(value, entities, arena, "with")?);
    }
    let mut without = Vec::new();
    for value in &spec.without {
        without.push(component_id(value, entities, arena, "without")?);
    }
    if let Some(both) = components.iter().chain(&with).find(|c| without.contains(c)) {
        let name = entities.world().registry().info(*both).name.clone();
        return Err(mlua::Error::runtime(format!(
            "the query both needs and excludes {name}"
        )));
    }
    let world = entities.world_mut();
    let mut builder = world.query();
    for &id in &components {
        builder = if writes.contains(&id) {
            builder.write_id(id)
        } else {
            builder.read_id(id)
        };
    }
    for &id in &with {
        builder = builder.with_id(id);
    }
    for &id in &without {
        builder = builder.without_id(id);
    }
    let query = builder.build();
    let registry = world.registry();
    let mut slots = Vec::new();
    for (table, &id) in components.iter().enumerate() {
        let info = registry.info(id);
        for (index, field) in info.fields.iter().enumerate() {
            slots.push(Slot {
                component: id,
                field: index as u16,
                kind: field.kind,
                write: writes.contains(&id),
                label: format!("{}.{}", info.name, field.name),
                name: field.name.clone(),
                table,
            });
        }
    }
    let names = |ids: &[ComponentId]| -> Vec<String> {
        ids.iter()
            .map(|id| registry.info(*id).name.clone())
            .collect()
    };
    let reads = names(&components);
    let written = names(&writes);
    Ok((world.id(), query, slots, reads, written))
}

const DRIVER: &str = r#"
local run, step, chunk = ...
return function()
    local dt = step()
    while dt do
        run(dt, chunk)
        dt = step()
    end
end
"#;

#[allow(clippy::too_many_arguments)]
pub(crate) fn register(
    lua: &Lua,
    ctx: &Ctx,
    name: String,
    phase: SystemPhase,
    owner: InstanceId,
    group: Option<InstanceId>,
    spec: QuerySpec,
    run: Function,
) -> mlua::Result<()> {
    if spec.components.is_empty() {
        return Err(mlua::Error::runtime(format!(
            "the system {name} has no query: :query(Entity.Transform, ...) before :eachChunk"
        )));
    }
    let (world, query, slots, reads, writes) = resolve(lua, ctx, &spec)?;
    let slots: Arc<[Slot]> = slots.into();
    let chunk = lua.create_table()?;
    let mut component_tables = Vec::with_capacity(spec.components.len());
    let cursor = Arc::new(Mutex::new(Cursor {
        slots: Arc::clone(&slots),
        records: Vec::new(),
        columns: Vec::new(),
        at: 0,
        structure: 0,
        filled: Vec::new(),
        entities_filled: false,
        tables: (0..slots.len()).map(|_| None).collect(),
        entities_table: None,
        component_tables: Vec::new(),
        chunk: None,
        rows: 0,
        despawns: Vec::new(),
        shared_next: None,
        dt: 0.0,
        count_key: None,
    }));
    for (index, key) in spec.components.iter().enumerate() {
        let table = lua.create_table()?;
        let fields: Vec<(String, usize)> = slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.table == index)
            .map(|(i, s)| (s.name.clone(), i))
            .collect();
        let metatable = lua.create_table()?;
        let fill_cursor = Arc::clone(&cursor);
        let component_name = reads[index].clone();
        metatable.raw_set(
            "__index",
            lua.create_function(move |lua, (this, key): (Table, Value)| {
                let Value::String(key) = &key else {
                    return Ok(Value::Nil);
                };
                let key = key.to_str()?;
                let Some(&(_, slot)) = fields.iter().find(|(name, _)| *name == *key) else {
                    return Err(mlua::Error::runtime(format!(
                        "{component_name} has no field {:?}; its fields are {}",
                        &*key,
                        if fields.is_empty() {
                            "none (it is a tag)".to_owned()
                        } else {
                            fields
                                .iter()
                                .map(|(n, _)| n.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        }
                    )));
                };
                let _ = this;
                let mut cursor = fill_cursor.lock();
                if cursor.filled.contains(&slot)
                    && let Some(column) = &cursor.tables[slot]
                {
                    return Ok(Value::Table(column.clone()));
                }
                let column = fill(lua, &mut cursor, slot)?;
                Ok(Value::Table(column))
            })?,
        )?;
        table.try_set_metatable(Some(metatable))?;
        chunk.raw_set(key.clone(), &table)?;
        component_tables.push(table);
    }
    let chunk_meta = lua.create_table()?;
    let entities_cursor = Arc::clone(&cursor);
    let despawn_cursor = Arc::clone(&cursor);
    let despawn = lua.create_function(move |_, (_, i): (Value, Value)| {
        let i = match i {
            Value::Integer(i) => i as usize,
            Value::Number(n) if n >= 1.0 && n.fract() == 0.0 => n as usize,
            other => {
                return Err(mlua::Error::runtime(format!(
                    "chunk:despawn takes a row (1 to chunk.count), got a {}",
                    lua_type_name(&other)
                )));
            }
        };
        let mut cursor = despawn_cursor.lock();
        let Some(entity) = cursor.entity(i) else {
            return Err(mlua::Error::runtime(format!(
                "chunk:despawn({i}): the chunk has rows 1 to {}",
                cursor.record().map_or(0, |r| r.count)
            )));
        };
        cursor.despawns.push(entity);
        Ok(())
    })?;
    chunk_meta.raw_set(
        "__index",
        lua.create_function(move |lua, (this, key): (Table, Value)| {
            let Value::String(key) = &key else {
                return Ok(Value::Nil);
            };
            match &*key.to_str()? {
                "despawn" => Ok(Value::Function(despawn.clone())),
                "entities" => {
                    let _ = this;
                    let mut cursor = entities_cursor.lock();
                    if cursor.entities_filled
                        && let Some(column) = &cursor.entities_table
                    {
                        return Ok(Value::Table(column.clone()));
                    }
                    let column = fill_entities(lua, &mut cursor)?;
                    Ok(Value::Table(column))
                }
                _ => Ok(Value::Nil),
            }
        })?,
    )?;
    chunk.try_set_metatable(Some(chunk_meta))?;
    let count_key = lua.create_string("count")?;
    chunk.raw_set(&count_key, 0)?;
    {
        let mut c = cursor.lock();
        c.component_tables = component_tables;
        c.chunk = Some(chunk.clone());
        c.count_key = Some(count_key);
    }
    let step_cursor = Arc::clone(&cursor);
    let step_ctx = ctx.clone();
    let step = lua.create_function(move |lua, ()| {
        let mut cursor = step_cursor.lock();
        finish_chunk(lua, &step_ctx, &mut cursor)?;
        Ok(next_chunk(&mut cursor)?.then_some(f64::from(cursor.dt)))
    })?;
    let driver: Function =
        lua.load(DRIVER)
            .set_name("=Entities.system")
            .call((run.clone(), step, chunk))?;
    let mut scripts = ctx.entity_scripts.borrow_mut();
    if let Some(old) = scripts
        .systems
        .iter()
        .position(|s| s.name == name && s.owner == owner && s.group == group)
    {
        scripts.systems.remove(old);
    }
    scripts.systems.push(ScriptSystem {
        name,
        phase,
        owner,
        group,
        spec,
        query: Some((world, query)),
        reads,
        writes,
        cursor,
        vm: lua.weak(),
        run,
        driver,
        thread: None,
        outcome: None,
        ms: 0.0,
        failed: false,
    });
    Ok(())
}

fn fill(lua: &Lua, cursor: &mut Cursor, slot: usize) -> mlua::Result<Table> {
    let Some(record) = cursor.record() else {
        return Err(mlua::Error::runtime(
            "a chunk's columns are read while its system runs",
        ));
    };
    let (ptr, _) = cursor.columns[record.first + slot];
    let kind = cursor.slots[slot].kind;
    let count = record.count;
    let table = column_table(lua, &mut cursor.tables[slot], count)?;
    if !ptr.is_null() {
        fill_column(lua, &table, kind, ptr, count)?;
    }
    cursor.filled.push(slot);
    Ok(table)
}

fn fill_entities(lua: &Lua, cursor: &mut Cursor) -> mlua::Result<Table> {
    let Some(record) = cursor.record() else {
        return Err(mlua::Error::runtime(
            "a chunk's entities are read while its system runs",
        ));
    };
    let count = record.count;
    let table = column_table(lua, &mut cursor.entities_table, count)?;
    table.with_array_slots(|slots| {
        for i in 0..count {
            // SAFETY: `i < count`, within the chunk's written rows.
            let entity = unsafe { *record.entities.add(i) };
            slots.set_light(i, entity.to_bits() as usize as *mut _);
        }
        for i in count..slots.len() {
            slots.set_nil(i);
        }
    });
    cursor.entities_filled = true;
    Ok(table)
}

fn column_table(lua: &Lua, kept: &mut Option<Table>, count: usize) -> mlua::Result<Table> {
    if let Some(table) = kept
        && table.with_array_slots(|s| s.len()) >= count
    {
        return Ok(table.clone());
    }
    let table = lua.create_table_with_capacity(count.next_power_of_two().max(64), 0)?;
    table.with_array_slots(|slots| {
        for i in 0..slots.len() {
            slots.set_boolean(i, false);
        }
    });
    *kept = Some(table.clone());
    Ok(table)
}

fn read_f32(ptr: *const u8, i: usize) -> f32 {
    // SAFETY: the caller passes a column of `count` 4-byte elements.
    unsafe { ptr.add(i * 4).cast::<f32>().read_unaligned() }
}

fn fill_column(
    lua: &Lua,
    table: &Table,
    kind: FieldKind,
    ptr: *mut u8,
    count: usize,
) -> mlua::Result<()> {
    // SAFETY: `ptr` addresses a column of `count` elements of `kind`.
    let fast = table.with_array_slots(|slots| {
        match kind {
            FieldKind::F32 => {
                for i in 0..count {
                    slots.set_number(i, f64::from(read_f32(ptr, i)));
                }
            }
            FieldKind::I32 => {
                for i in 0..count {
                    let v = unsafe { ptr.add(i * 4).cast::<i32>().read_unaligned() };
                    slots.set_number(i, f64::from(v));
                }
            }
            FieldKind::U32 | FieldKind::Enum => {
                for i in 0..count {
                    let v = unsafe { ptr.add(i * 4).cast::<u32>().read_unaligned() };
                    slots.set_number(i, f64::from(v));
                }
            }
            FieldKind::U16 => {
                for i in 0..count {
                    let v = unsafe { ptr.add(i * 2).cast::<u16>().read_unaligned() };
                    slots.set_number(i, f64::from(v));
                }
            }
            FieldKind::U8 => {
                for i in 0..count {
                    slots.set_number(i, f64::from(unsafe { *ptr.add(i) }));
                }
            }
            FieldKind::Bool => {
                for i in 0..count {
                    slots.set_boolean(i, unsafe { *ptr.add(i) } != 0);
                }
            }
            FieldKind::Vec3 | FieldKind::Color => {
                for i in 0..count {
                    let base = ptr.wrapping_add(i * 12);
                    slots.set_vector(i, [read_f32(base, 0), read_f32(base, 1), read_f32(base, 2)]);
                }
            }
            FieldKind::Entity => {
                for i in 0..count {
                    let bits = unsafe { ptr.add(i * 8).cast::<u64>().read_unaligned() };
                    if Entity::from_bits(bits).is_null() {
                        slots.set_nil(i);
                    } else {
                        slots.set_light(i, bits as usize as *mut _);
                    }
                }
            }
            _ => return false,
        }
        true
    });
    if fast {
        return Ok(());
    }
    for i in 0..count {
        let value = match kind {
            FieldKind::Quat => {
                let base = ptr.wrapping_add(i * 16);
                let q = asterune_entities::glam::Quat::from_xyzw(
                    read_f32(base, 0),
                    read_f32(base, 1),
                    read_f32(base, 2),
                    read_f32(base, 3),
                );
                mlua::IntoLua::into_lua(
                    LuaTransform {
                        position: asterune_entities::glam::Vec3::ZERO,
                        rotation: q,
                        ..LuaTransform::IDENTITY
                    },
                    lua,
                )?
            }
            FieldKind::Vec2 => {
                let base = ptr.wrapping_add(i * 8);
                mlua::IntoLua::into_lua(
                    LuaVec2(asterune_entities::glam::Vec2::new(
                        read_f32(base, 0),
                        read_f32(base, 1),
                    )),
                    lua,
                )?
            }
            _ => Value::Nil,
        };
        table.raw_seti(i + 1, value)?;
    }
    Ok(())
}

fn write_back(table: &Table, slot: &Slot, ptr: *mut u8, count: usize) -> mlua::Result<()> {
    let wrong = |i: usize, got: &str| {
        mlua::Error::runtime(format!(
            "{}[{}] is a {got}, and it holds {}",
            slot.label,
            i + 1,
            crate::entities::script::kind_expects(slot.kind)
        ))
    };
    let slow = matches!(
        slot.kind,
        FieldKind::Quat | FieldKind::Vec2 | FieldKind::Color
    );
    // SAFETY: The query grants exclusive access to `count` elements of the slot type.
    let fast: mlua::Result<bool> = table.with_array_slots(|slots| {
        match slot.kind {
            FieldKind::F32 => {
                for i in 0..count {
                    let v = slots
                        .number(i)
                        .ok_or_else(|| wrong(i, slots.type_name(i)))?;
                    unsafe { ptr.add(i * 4).cast::<f32>().write_unaligned(v as f32) };
                }
            }
            FieldKind::I32 => {
                for i in 0..count {
                    let v = slots
                        .number(i)
                        .ok_or_else(|| wrong(i, slots.type_name(i)))?;
                    unsafe { ptr.add(i * 4).cast::<i32>().write_unaligned(v as i32) };
                }
            }
            FieldKind::U32 | FieldKind::Enum => {
                for i in 0..count {
                    let v = slots
                        .number(i)
                        .ok_or_else(|| wrong(i, slots.type_name(i)))?;
                    unsafe {
                        ptr.add(i * 4)
                            .cast::<u32>()
                            .write_unaligned(v.max(0.0) as u32)
                    };
                }
            }
            FieldKind::U16 => {
                for i in 0..count {
                    let v = slots
                        .number(i)
                        .ok_or_else(|| wrong(i, slots.type_name(i)))?;
                    unsafe {
                        ptr.add(i * 2)
                            .cast::<u16>()
                            .write_unaligned(v.max(0.0) as u16)
                    };
                }
            }
            FieldKind::U8 => {
                for i in 0..count {
                    let v = slots
                        .number(i)
                        .ok_or_else(|| wrong(i, slots.type_name(i)))?;
                    unsafe { *ptr.add(i) = v.max(0.0) as u8 };
                }
            }
            FieldKind::Bool => {
                for i in 0..count {
                    let v = slots
                        .boolean(i)
                        .ok_or_else(|| wrong(i, slots.type_name(i)))?;
                    unsafe { *ptr.add(i) = u8::from(v) };
                }
            }
            FieldKind::Vec3 => {
                for i in 0..count {
                    let v = slots
                        .vector(i)
                        .ok_or_else(|| wrong(i, slots.type_name(i)))?;
                    unsafe { ptr.add(i * 12).cast::<[f32; 3]>().write_unaligned(v) };
                }
            }
            FieldKind::Entity => {
                for i in 0..count {
                    let bits = match slots.light(i) {
                        Some(p) => p as usize as u64,
                        None if slots.type_name(i) == "nil" => Entity::NULL.to_bits(),
                        None => return Err(wrong(i, slots.type_name(i))),
                    };
                    unsafe { ptr.add(i * 8).cast::<u64>().write_unaligned(bits) };
                }
            }
            FieldKind::Color => {
                for i in 0..count {
                    match slots.vector(i) {
                        Some(v) => unsafe { ptr.add(i * 12).cast::<[f32; 3]>().write_unaligned(v) },
                        None => return Ok(false),
                    }
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    });
    if fast? || !slow {
        return Ok(());
    }
    for i in 0..count {
        let value: Value = table.raw_get(i + 1)?;
        match (slot.kind, &value) {
            (FieldKind::Quat, Value::UserData(data)) if data.is::<LuaTransform>() => {
                let q = data.borrow::<LuaTransform>()?.rotation.normalize();
                unsafe {
                    ptr.add(i * 16)
                        .cast::<[f32; 4]>()
                        .write_unaligned(q.to_array())
                };
            }
            (FieldKind::Vec2, Value::UserData(data)) if data.is::<LuaVec2>() => {
                let v = data.borrow::<LuaVec2>()?.0;
                unsafe {
                    ptr.add(i * 8)
                        .cast::<[f32; 2]>()
                        .write_unaligned(v.to_array())
                };
            }
            (FieldKind::Color, Value::Vector(v)) => unsafe {
                ptr.add(i * 12)
                    .cast::<[f32; 3]>()
                    .write_unaligned([v.x(), v.y(), v.z()])
            },
            (FieldKind::Color, Value::UserData(data)) if data.is::<LuaColor>() => {
                let c = data.borrow::<LuaColor>()?.0;
                unsafe { ptr.add(i * 12).cast::<[f32; 3]>().write_unaligned(c) };
            }
            _ => return Err(wrong(i, &lua_type_name(&value))),
        }
    }
    Ok(())
}

fn finish_chunk(lua: &Lua, ctx: &Ctx, cursor: &mut Cursor) -> mlua::Result<()> {
    let _ = lua;
    let Some(record) = cursor.record() else {
        return Ok(());
    };
    let writes = cursor.filled.iter().any(|&s| cursor.slots[s].write);
    if writes {
        let structure = ctx.world.borrow().entities().world().structure_revision();
        if structure != cursor.structure {
            cursor.at = cursor.records.len() + 1;
            return Err(mlua::Error::runtime(
                "the entity world changed shape while a system ran (something despawned or \
                 spawned entities directly, such as Foliage:Promote): its writes to this chunk \
                 were dropped. Do that from a script outside the system, or after it",
            ));
        }
    }
    let filled = std::mem::take(&mut cursor.filled);
    let mut result = Ok(());
    for &slot in &filled {
        let info = &cursor.slots[slot];
        if !info.write || result.is_err() {
            continue;
        }
        let (ptr, mark) = cursor.columns[record.first + slot];
        let Some(table) = &cursor.tables[slot] else {
            continue;
        };
        if ptr.is_null() {
            continue;
        }
        result = write_back(table, info, ptr, record.count);
        if result.is_ok()
            && let Some(mark) = mark
        {
            // SAFETY: the structure is as when gathered (checked above).
            unsafe { mark.mark() };
        }
    }
    cursor.filled = filled;
    cursor.filled.clear();
    cursor.entities_filled = false;
    result
}

fn next_chunk(cursor: &mut Cursor) -> mlua::Result<bool> {
    if cursor.at > cursor.records.len() {
        return Ok(false);
    }
    match &cursor.shared_next {
        Some(next) => {
            let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            cursor.at = index.min(cursor.records.len()) + 1;
        }
        None => cursor.at += 1,
    }
    let Some(record) = cursor.record() else {
        return Ok(false);
    };
    cursor.rows += record.count as u64;
    if let (Some(chunk), Some(key)) = (&cursor.chunk, &cursor.count_key)
        && !chunk.set_existing_number(key, record.count as f64)
    {
        chunk.raw_set(key, record.count)?;
    }
    Ok(true)
}

fn gather(ctx: &Ctx, system: &mut ScriptSystem, lua: &Lua) -> mlua::Result<()> {
    let world_id = ctx.world.borrow().entities().world().id();
    if system.query.as_ref().is_none_or(|(w, _)| *w != world_id) {
        let (world, query, slots, reads, writes) = resolve(lua, ctx, &system.spec)?;
        system.query = Some((world, query));
        system.reads = reads;
        system.writes = writes;
        let mut cursor = system.cursor.lock();
        if cursor.slots.len() != slots.len() {
            return Err(mlua::Error::runtime(
                "an entity component's fields changed under a running system: restart the place",
            ));
        }
        cursor.slots = slots.into();
    }
    let mut world = ctx.world.borrow_mut();
    let entities = world.entities_mut().world_mut();
    let (_, query) = system.query.as_mut().expect("resolved");
    let mut cursor = system.cursor.lock();
    let cursor = &mut *cursor;
    cursor.records.clear();
    cursor.columns.clear();
    cursor.filled.clear();
    cursor.at = 0;
    cursor.despawns.clear();
    cursor.shared_next = None;
    let slots = Arc::clone(&cursor.slots);
    let (records, columns) = (&mut cursor.records, &mut cursor.columns);
    query.for_each_chunk(entities, |view| {
        let first = columns.len();
        for slot in slots.iter() {
            // SAFETY: the pointers are used while the structure stays as
            // it is (checked before each write-back), within `len` rows.
            let column = unsafe { view.column_unmarked(slot.component, slot.field) };
            columns.push(match column {
                Some((ptr, _, mark)) => (ptr, slot.write.then_some(mark)),
                None => (std::ptr::null_mut(), None),
            });
        }
        records.push(Record {
            count: view.len(),
            entities: view.entities().as_ptr(),
            first,
        });
    });
    cursor.structure = entities.structure_revision();
    Ok(())
}

fn call_driver(lua: &Lua, ctx: &Ctx, system: &mut ScriptSystem, dt: f32) -> Result<(), String> {
    let thread = match &system.thread {
        Some(thread) if thread.thread.status() != ThreadStatus::Resumable => {
            thread
                .thread
                .reset(system.driver.clone())
                .map_err(|e| e.to_string())?;
            thread.clone()
        }
        _ => {
            let thread = lua
                .create_thread(system.driver.clone())
                .map_err(|e| e.to_string())?;
            inherit_identity(lua, &thread, &system.run);
            inherit_group(lua, &thread, &system.run);
            let thread = VmThread::new(lua, thread);
            system.thread = Some(thread.clone());
            thread
        }
    };
    system.cursor.lock().dt = dt;
    let outcome = ctx.resume_thread_for(&thread, MultiValue::new());
    match outcome {
        Some(Err(error)) => Err(error.to_string()),
        _ if thread.status() == ThreadStatus::Resumable => {
            system.thread = None;
            Err(
                "it waited (task.wait or another call that yields). A system runs every frame \
             and has to return"
                    .to_owned(),
            )
        }
        _ => Ok(()),
    }
}

pub(crate) fn run_system(
    lua: &Lua,
    ctx: &Ctx,
    system: &mut ScriptSystem,
    dt: f32,
) -> Result<(), String> {
    gather(ctx, system, lua).map_err(|e| e.to_string())?;
    if system.cursor.lock().records.is_empty() {
        return Ok(());
    }
    ctx.entity_scripts.borrow_mut().running += 1;
    let outcome = call_driver(lua, ctx, system, dt);
    ctx.entity_scripts.borrow_mut().running -= 1;
    let despawns = std::mem::take(&mut system.cursor.lock().despawns);
    {
        let mut world = ctx.world.borrow_mut();
        let entities = world.entities_mut().world_mut();
        for entity in &despawns {
            entities.despawn(*entity);
        }
        let mut scripts = ctx.entity_scripts.borrow_mut();
        if scripts.running == 0 {
            let mut deferred = std::mem::take(&mut scripts.deferred);
            drop(scripts);
            deferred.apply(entities);
            ctx.entity_scripts.borrow_mut().deferred = deferred;
        }
    }
    let mut cursor = system.cursor.lock();
    cursor.despawns = despawns;
    cursor.despawns.clear();
    outcome
}

pub(crate) fn run_phase(ctx: &Ctx, phase: SystemPhase, dt: f32) -> Vec<String> {
    let _work = crate::entities::script::ScriptWork::begin();
    let mut systems = {
        let mut scripts = ctx.entity_scripts.borrow_mut();
        if scripts
            .systems
            .iter()
            .all(|s| s.phase != phase || s.group.is_some())
        {
            return Vec::new();
        }
        std::mem::take(&mut scripts.systems)
    };
    {
        let world = ctx.world.borrow();
        let arena = world.instances();
        systems
            .retain(|s| crate::entities::in_tree(arena, s.owner) && s.vm.try_upgrade().is_some());
    }
    let mut errors = Vec::new();
    for system in systems
        .iter_mut()
        .filter(|s| s.phase == phase && s.group.is_none())
    {
        let started = Instant::now();
        system.cursor.lock().rows = 0;
        let Some(lua) = system.vm.try_upgrade() else {
            continue;
        };
        let result = run_system(&lua, ctx, system, dt);
        system.ms = started.elapsed().as_secs_f32() * 1000.0;
        match result {
            Ok(()) => system.failed = false,
            Err(error) => {
                if !system.failed {
                    errors.push(format!("entity system {}: {error}", system.name));
                }
                system.failed = true;
            }
        }
    }
    let mut scripts = ctx.entity_scripts.borrow_mut();
    let added = std::mem::take(&mut scripts.systems);
    scripts.systems = systems;
    scripts.systems.extend(added);
    drop(scripts);
    publish_rows(ctx);
    errors
}

fn publish_rows(ctx: &Ctx) {
    let scripts = ctx.entity_scripts.borrow();
    let mut world = ctx.world.borrow_mut();
    let rows = world.entities_mut().script_rows_mut();
    if rows.len() == scripts.systems.len()
        && rows
            .iter()
            .zip(&scripts.systems)
            .all(|(row, s)| row.name == s.name && row.phase == s.phase)
    {
        for (row, s) in rows.iter_mut().zip(&scripts.systems) {
            row.ms = s.ms;
            row.rows = s.cursor.lock().rows;
        }
        return;
    }
    *rows = scripts
        .systems
        .iter()
        .map(|s| crate::entities::EntitySystemRow {
            name: s.name.clone(),
            phase: s.phase,
            ms: s.ms,
            rows: s.cursor.lock().rows,
            reads: s.reads.clone(),
            writes: s.writes.clone(),
            batch: 0,
            enabled: true,
        })
        .collect();
}

pub(crate) fn queue_parallel(
    ctx: &Ctx,
    dt: f32,
    mut push: impl FnMut(InstanceId, ParallelEntityWork),
) -> Vec<ScriptSystem> {
    let work = crate::entities::script::ScriptWork::begin();
    let mut parallel = {
        let mut scripts = ctx.entity_scripts.borrow_mut();
        if scripts.systems.iter().all(|s| s.group.is_none()) {
            return Vec::new();
        }
        let EntityScripts {
            systems, parallel, ..
        } = &mut *scripts;
        let mut i = 0;
        while i < systems.len() {
            if systems[i].group.is_some() {
                parallel.push(systems.remove(i));
            } else {
                i += 1;
            }
        }
        std::mem::take(parallel)
    };
    {
        let world = ctx.world.borrow();
        let arena = world.instances();
        parallel.retain(|s| {
            crate::entities::in_tree(arena, s.owner)
                && s.group.is_some_and(|g| crate::entities::in_tree(arena, g))
                && s.vm.try_upgrade().is_some()
        });
    }
    for first in 0..parallel.len() {
        if parallel[..first]
            .iter()
            .any(|s| s.name == parallel[first].name)
        {
            continue;
        }
        let gathered = match parallel[first].vm.try_upgrade() {
            Some(lua) => gather(ctx, &mut parallel[first], &lua),
            None => continue,
        };
        if let Err(error) = gathered {
            if !parallel[first].failed {
                ctx.push_error_log(format!("entity system {}: {error}", parallel[first].name));
            }
            parallel[first].failed = true;
            continue;
        }
        let next = {
            let mut scripts = ctx.entity_scripts.borrow_mut();
            let name = &parallel[first].name;
            match scripts.counters.get(name) {
                Some(next) => Arc::clone(next),
                None => {
                    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                    scripts.counters.insert(name.clone(), Arc::clone(&next));
                    next
                }
            }
        };
        next.store(0, std::sync::atomic::Ordering::Relaxed);
        let (records, columns, structure, slots) = {
            let mut cursor = parallel[first].cursor.lock();
            (
                std::mem::take(&mut cursor.records),
                std::mem::take(&mut cursor.columns),
                cursor.structure,
                cursor.slots.len(),
            )
        };
        for member in first..parallel.len() {
            if parallel[member].name != parallel[first].name {
                continue;
            }
            let mut cursor = parallel[member].cursor.lock();
            if cursor.slots.len() != slots {
                continue;
            }
            if member != first {
                cursor.records.clone_from(&records);
                cursor.columns.clone_from(&columns);
            }
            cursor.filled.clear();
            cursor.despawns.clear();
            cursor.at = 0;
            cursor.rows = 0;
            cursor.structure = structure;
            cursor.shared_next = Some(Arc::clone(&next));
        }
        let mut cursor = parallel[first].cursor.lock();
        cursor.records = records;
        cursor.columns = columns;
    }
    drop(work);
    for system in parallel.iter_mut() {
        let group = system.group.expect("a parallel system");
        push(
            group,
            ParallelEntityWork {
                system: system as *mut ScriptSystem,
                dt,
            },
        );
    }
    parallel
}

pub(crate) struct ParallelEntityWork {
    system: *mut ScriptSystem,
    dt: f32,
}

// SAFETY: each work item is the only access to its system during the
// barrier, and runs on the lane of the system's Astra state.
unsafe impl Send for ParallelEntityWork {}

impl ParallelEntityWork {
    fn system(&mut self) -> &mut ScriptSystem {
        // SAFETY: see the type.
        unsafe { &mut *self.system }
    }

    pub(crate) fn state(&self) -> Option<u32> {
        // SAFETY: see the type.
        let vm = unsafe { &*self.system }.vm.try_upgrade()?;
        Some(crate::scripting::parallel::groups::state_id(&vm))
    }

    pub(crate) fn run(mut self, ctx: &Ctx) {
        let _work = crate::entities::script::ScriptWork::begin();
        let started = Instant::now();
        let dt = self.dt;
        let system = self.system();
        let result = match system.vm.try_upgrade() {
            Some(lua) if !system.cursor.lock().records.is_empty() => {
                call_driver(&lua, ctx, system, dt)
            }
            _ => Ok(()),
        };
        system.ms = started.elapsed().as_secs_f32() * 1000.0;
        system.outcome = result.err();
    }
}

pub(crate) fn collect_parallel(ctx: &Ctx, mut parallel: Vec<ScriptSystem>) -> (f32, Vec<String>) {
    if parallel.is_empty() {
        return (0.0, Vec::new());
    }
    let _work = crate::entities::script::ScriptWork::begin();
    let mut errors = Vec::new();
    let mut slowest = 0.0f32;
    {
        let mut world = ctx.world.borrow_mut();
        let entities = world.entities_mut().world_mut();
        for system in parallel.iter_mut() {
            slowest = slowest.max(system.ms);
            for entity in system.cursor.lock().despawns.drain(..) {
                entities.despawn(entity);
            }
            match system.outcome.take() {
                None => system.failed = false,
                Some(error) => {
                    if !system.failed {
                        errors.push(format!("entity system {}: {error}", system.name));
                    }
                    system.failed = true;
                }
            }
        }
    }
    {
        let mut scripts = ctx.entity_scripts.borrow_mut();
        scripts.systems.append(&mut parallel);
        scripts.parallel = parallel;
    }
    publish_rows(ctx);
    (slowest, errors)
}

pub(crate) fn caller_script(lua: &Lua) -> Option<InstanceId> {
    let function = lua.stack_function(1)?;
    let env = function.environment()?;
    let script: Value = env.raw_get("script").ok()?;
    match crate::scripting::instances::tree::instance_ref(&script) {
        crate::scripting::instances::tree::InstanceRef::Id(id) => Some(id),
        _ => None,
    }
}

#[derive(Clone)]
pub(crate) struct LuaSystemBuilder {
    pub(crate) name: String,
    pub(crate) phase: SystemPhase,
    pub(crate) owner: Option<InstanceId>,
    pub(crate) group: Option<InstanceId>,
    pub(crate) spec: QuerySpec,
    pub(crate) ctx: Ctx,
    pub(crate) done: bool,
}

impl UserData for LuaSystemBuilder {
    fn add_fields<F: mlua::UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "EntitySystem");
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        fn add(
            this: &LuaSystemBuilder,
            args: MultiValue,
            what: &str,
            pick: fn(&mut QuerySpec) -> &mut Vec<Value>,
        ) -> mlua::Result<LuaSystemBuilder> {
            let mut next = this.clone();
            next.done = false;
            for value in args {
                super::values::component_name(&value, what)?;
                pick(&mut next.spec).push(value);
            }
            Ok(next)
        }
        methods.add_method("query", |_, this, args: MultiValue| {
            add(this, args, ":query", |s| &mut s.components)
        });
        methods.add_method("writes", |_, this, args: MultiValue| {
            add(this, args, ":writes", |s| &mut s.writes)
        });
        methods.add_method("with", |_, this, args: MultiValue| {
            add(this, args, ":with", |s| &mut s.with)
        });
        methods.add_method("without", |_, this, args: MultiValue| {
            add(this, args, ":without", |s| &mut s.without)
        });
        methods.add_method_mut("eachChunk", |lua, this, run: Value| {
            let Value::Function(run) = run else {
                return Err(mlua::Error::runtime(format!(
                    ":eachChunk takes the function to run on each chunk, \
                         function(dt, chunk) ... end, got a {}",
                    lua_type_name(&run)
                )));
            };
            if this.done {
                return Err(mlua::Error::runtime(format!(
                    "the system {} is registered already",
                    this.name
                )));
            }
            let owner = match this.owner.or_else(|| caller_script(lua)) {
                Some(owner) => owner,
                None => {
                    return Err(mlua::Error::runtime(
                        "Entities.system needs an owner: { owner = script }",
                    ));
                }
            };
            register(
                lua,
                &this.ctx,
                this.name.clone(),
                this.phase,
                owner,
                this.group,
                this.spec.clone(),
                run,
            )?;
            this.done = true;
            Ok(())
        });
    }
}

pub(crate) fn each_chunk_now(
    lua: &Lua,
    ctx: &Ctx,
    spec: QuerySpec,
    run: Function,
) -> mlua::Result<()> {
    let owner = caller_script(lua).unwrap_or(0);
    let mut system = {
        register(
            lua,
            ctx,
            "\0eachChunk".to_owned(),
            SystemPhase::BeforeSimulation,
            owner,
            None,
            spec,
            run,
        )?;
        let mut scripts = ctx.entity_scripts.borrow_mut();
        let index = scripts
            .systems
            .iter()
            .rposition(|s| s.name == "\0eachChunk")
            .expect("just registered");
        scripts.systems.remove(index)
    };
    run_system(lua, ctx, &mut system, 0.0).map_err(mlua::Error::runtime)
}
