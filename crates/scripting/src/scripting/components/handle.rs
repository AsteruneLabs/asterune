use std::collections::HashMap;
use std::sync::Arc;

use mlua::{Function, Lua, Table, Value};

use super::api::{error, field_index, instance_name};
use super::values::{field_from_lua, field_to_lua, lua_type_name};
use crate::instance::ecs::{
    Column, ComponentDef, ComponentError, ComponentKey, FieldType, FieldValue,
};
use crate::instance::{InstanceArena, InstanceId};
use crate::phase;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::systems::tracking;

struct Slot {
    name: Arc<str>,
    store: u64,
    names_revision: u64,
    key: Option<ComponentKey>,
    def: Option<Arc<ComponentDef>>,
    fields: Vec<u16>,
}

#[derive(Default)]
struct Names {
    slots: Vec<Slot>,
    slot_of: HashMap<Arc<str>, u32>,
    fields: Vec<Arc<str>>,
    field_of: HashMap<Arc<str>, u32>,
}

impl Names {
    fn slot(&mut self, name: &Arc<str>) -> u32 {
        if let Some(slot) = self.slot_of.get(name) {
            return *slot;
        }
        let slot = self.slots.len() as u32;
        self.slots.push(Slot {
            name: Arc::clone(name),
            store: 0,
            names_revision: 0,
            key: None,
            def: None,
            fields: Vec::new(),
        });
        self.slot_of.insert(Arc::clone(name), slot);
        slot
    }

    fn field(&mut self, name: &str) -> u32 {
        if let Some(id) = self.field_of.get(name) {
            return *id;
        }
        let name: Arc<str> = Arc::from(name);
        self.fields.push(Arc::clone(&name));
        let id = self.fields.len() as u32;
        self.field_of.insert(name, id);
        id
    }

    #[inline]
    fn resolve<'a>(
        &mut self,
        arena: &'a InstanceArena,
        slot: u32,
        name: u32,
    ) -> Result<(ComponentKey, &'a ComponentDef, usize), ComponentError> {
        let Names { slots, fields, .. } = self;
        let slot = &mut slots[slot as usize];
        let store = arena.components();
        let key = match slot.key {
            Some(key)
                if slot.store == store.store_id()
                    && slot.names_revision == store.names_revision() =>
            {
                key
            }
            _ => {
                let key = store
                    .key(&slot.name)
                    .ok_or_else(|| ComponentError::Unknown {
                        name: slot.name.to_string(),
                    })?;
                slot.store = store.store_id();
                slot.names_revision = store.names_revision();
                slot.key = Some(key);
                slot.def = None;
                slot.fields.clear();
                key
            }
        };
        let def = store
            .definition(key)
            .ok_or_else(|| ComponentError::Undefined {
                component: slot.name.to_string(),
            })?;
        if !slot
            .def
            .as_ref()
            .is_some_and(|cached| Arc::ptr_eq(cached, def))
        {
            slot.def = Some(Arc::clone(def));
            slot.fields.clear();
        }
        let at = name as usize;
        if let Some(&cached) = slot.fields.get(at)
            && cached != 0
        {
            return Ok((key, def, usize::from(cached - 1)));
        }
        let index = field_index(def, &fields[name as usize - 1])?;
        if slot.fields.len() <= at {
            slot.fields.resize(at + 1, 0);
        }
        slot.fields[at] = index as u16 + 1;
        Ok((key, def, index))
    }
}

pub(crate) struct NamesCell(std::cell::RefCell<Names>);

// SAFETY: The owning Astra state serializes access, including transfers between threads.
unsafe impl Sync for NamesCell {}

impl NamesCell {
    fn new() -> Self {
        Self(std::cell::RefCell::new(Names::default()))
    }

    #[inline]
    fn lock(&self) -> std::cell::RefMut<'_, Names> {
        self.0.borrow_mut()
    }
}

const KIT: &str = "asterune_component_handles";

fn read(
    ctx: &Ctx,
    lua: &Lua,
    names: &NamesCell,
    id: InstanceId,
    slot: u32,
    name: u32,
) -> mlua::Result<Value> {
    let mut reference = None;
    let value = ctx.world.with_read(|world| {
        let arena = world.instances();
        let mut names = names.lock();
        let (key, def, index) = names.resolve(arena, slot, name).map_err(error)?;
        let component = &names.slots[slot as usize].name;
        let Some(row) = arena
            .readable_slot(id)
            .and_then(|slot| arena.components().typed_row(key, slot))
        else {
            return Err(error(ComponentError::NotPresent {
                component: component.to_string(),
                instance: instance_name(arena, id),
            }));
        };
        tracking::note_read(key);
        let value = if phase::in_parallel()
            && let Some(value) = super::recorded::recorded_value(key, row as u32, index as u8)
        {
            value
        } else {
            let store = arena.components();
            if let Some(numbers) = store.column(key, index).and_then(Column::as_numbers) {
                return Ok(Value::Number(numbers[row]));
            }
            store.value(key, row, index)
        };
        if let FieldValue::Ref(target) = value {
            reference = Some(target);
            return Ok(Value::Nil);
        }
        field_to_lua(lua, ctx, &def.fields[index].ty, &value)
    })?;
    match reference {
        Some(target) => super::values::ref_to_lua(lua, ctx, target),
        None => Ok(value),
    }
}

fn write(
    ctx: &Ctx,
    names: &NamesCell,
    id: InstanceId,
    slot: u32,
    name: u32,
    value: &Value,
) -> mlua::Result<()> {
    let parallel = phase::in_parallel();
    let mut names = names.lock();
    let not_present = |names: &Names, arena: &InstanceArena| {
        error(ComponentError::NotPresent {
            component: names.slots[slot as usize].name.to_string(),
            instance: instance_name(arena, id),
        })
    };
    if parallel {
        return ctx.world.with_read(|world| {
            let arena = world.instances();
            let (key, def, index) = names.resolve(arena, slot, name).map_err(error)?;
            let value = field_from_lua(&def.name, &def.fields[index], value).map_err(error)?;
            arena
                .check_component_ref(key, index, &value)
                .map_err(error)?;
            let Some(row) = arena
                .readable_slot(id)
                .and_then(|slot| arena.components().typed_row(key, slot))
            else {
                return Err(not_present(&names, arena));
            };
            super::recorded::record(id, key, row as u32, index as u8, value);
            tracking::note_write(id, key, index as u8);
            Ok(())
        });
    }
    let resolved = super::values::resolve_instance(value);
    let mut world = ctx.world.borrow_mut();
    let arena = world.instances_mut();
    let (key, index, value): (ComponentKey, usize, FieldValue) = {
        let (key, def, index) = names.resolve(arena, slot, name).map_err(error)?;
        let value =
            super::values::field_from_lua_resolved(&def.name, &def.fields[index], value, resolved)
                .map_err(error)?;
        (key, index, value)
    };
    match arena.set_checked_component_field(id, key, index, &value) {
        Ok(_) => {}
        Err(ComponentError::Missing | ComponentError::NotPresent { .. }) => {
            return Err(not_present(&names, arena));
        }
        Err(other) => return Err(error(other)),
    }
    tracking::note_write(id, key, index as u8);
    Ok(())
}

fn parts(lua: &Lua, handle: &Table) -> mlua::Result<(InstanceId, u32)> {
    let keys: Table = lua.named_registry_value("asterune_component_handle_keys")?;
    let id: f64 = handle.raw_get(keys.raw_get::<Table>(1)?)?;
    let slot: f64 = handle.raw_get(keys.raw_get::<Table>(2)?)?;
    Ok((id as InstanceId, slot as u32))
}

fn get_row(ctx: &Ctx, lua: &Lua, names: &NamesCell, handle: &Table) -> mlua::Result<Table> {
    let (id, slot) = parts(lua, handle)?;
    let name = Arc::clone(&names.lock().slots[slot as usize].name);
    let (def, values) = {
        let world = ctx.world.borrow();
        let arena = world.instances();
        let (key, def) = super::api::present(arena, &name, id).map_err(error)?;
        let mut values = arena
            .component_values(id, key)
            .expect("the row was just found");
        tracking::note_read(key);
        if phase::in_parallel()
            && let Some(row) = arena
                .readable_slot(id)
                .and_then(|slot| arena.components().typed_row(key, slot))
        {
            for (index, value) in values.iter_mut().enumerate() {
                if let Some(recorded) =
                    super::recorded::recorded_value(key, row as u32, index as u8)
                {
                    *value = recorded;
                }
            }
        }
        (def, values)
    };
    let table = lua.create_table_with_capacity(0, def.fields.len())?;
    for (field, value) in def.fields.iter().zip(&values) {
        table.set(
            field.name.as_str(),
            field_to_lua(lua, ctx, &field.ty, value)?,
        )?;
    }
    Ok(table)
}

fn set_row(
    ctx: &Ctx,
    lua: &Lua,
    names: &NamesCell,
    handle: &Table,
    values: &Table,
) -> mlua::Result<()> {
    let (id, slot) = parts(lua, handle)?;
    let name = Arc::clone(&names.lock().slots[slot as usize].name);
    if phase::in_parallel() {
        let world = ctx.world.borrow();
        let arena = world.instances();
        let (key, def) = super::api::present(arena, &name, id).map_err(error)?;
        let row = arena
            .readable_slot(id)
            .and_then(|slot| arena.components().typed_row(key, slot))
            .expect("present") as u32;
        let writes = super::api::field_writes(&def, values)?;
        for (index, value) in &writes {
            arena
                .check_component_ref(key, *index, value)
                .map_err(error)?;
        }
        for (index, value) in writes {
            super::recorded::record(id, key, row, index as u8, value);
            tracking::note_write(id, key, index as u8);
        }
        return Ok(());
    }
    let pending = super::api::pending_writes(&name, values)?;
    let mut world = ctx.world.borrow_mut();
    let arena = world.instances_mut();
    let (key, def) = super::api::present(arena, &name, id).map_err(error)?;
    let writes = super::api::resolve_writes(&def, pending)?;
    for (index, value) in &writes {
        arena
            .check_component_ref(key, *index, value)
            .map_err(error)?;
    }
    for (index, value) in &writes {
        arena
            .set_checked_component_field(id, key, *index, value)
            .map_err(error)?;
        tracking::note_write(id, key, *index as u8);
    }
    Ok(())
}

const ASTRA: &str = r#"
local read, write, slow, accessors, FAST = ...
local NAMES = {}
local ID, SLOT = {}, {}
local MARKER = {}
local METAS = {}
local function eq(a, b)
    return a[ID] == b[ID] and a[SLOT] == b[SLOT]
end
local function tostring_(handle)
    return slow(3, handle)
end
local function iter(handle)
    return slow(4, handle)
end
local function meta(slot)
    local found = METAS[slot]
    if found ~= nil then
        return found
    end
    found = {}
    found.__index, found.__newindex = accessors(NAMES, ID, slot, FAST, read, write, slow)
    found.__eq = eq
    found.__tostring = tostring_
    found.__iter = iter
    found.__asterune_handle = MARKER
    found.__metatable = "The metatable is locked"
    METAS[slot] = found
    return found
end
local CACHE = {}
local WEAK = { __mode = "v" }
local function handle(id, slot)
    local bySlot = CACHE[slot]
    if bySlot == nil then
        bySlot = setmetatable({}, WEAK)
        CACHE[slot] = bySlot
    end
    local found = bySlot[id]
    if found == nil then
        found = setmetatable({ [ID] = id, [SLOT] = slot }, meta(slot))
        bySlot[id] = found
    end
    return found
end
local function fill(column, ids, slot, from)
    for i = from or 1, #ids do
        column[i] = handle(ids[i], slot)
    end
end
local function get(h)
    return slow(5, h)
end
local function set(h, values)
    return slow(6, h, values)
end
return MARKER, CACHE, NAMES, get, set, handle, fill, { ID, SLOT }
"#;

fn kit(lua: &Lua, ctx: &Ctx) -> mlua::Result<(Arc<NamesCell>, Table, Function, Function)> {
    #[derive(Clone)]
    struct Stored {
        names: Arc<NamesCell>,
        handle: Function,
        fill: Function,
        lua_names: Table,
    }
    if let Some(stored) = lua.app_data_ref::<Stored>() {
        return Ok((
            Arc::clone(&stored.names),
            stored.lua_names.clone(),
            stored.handle.clone(),
            stored.fill.clone(),
        ));
    }
    let names: Arc<NamesCell> = Arc::new(NamesCell::new());
    let shared = super::api::shared_ctx(lua, ctx);
    let read_fn = {
        let (ctx, names) = (Arc::clone(&shared), Arc::clone(&names));
        lua.create_function(move |lua, (id, slot, name): (f64, f64, f64)| {
            read(
                &ctx,
                lua,
                &names,
                id as InstanceId,
                slot as u32,
                name as u32,
            )
        })?
    };
    let write_fn = {
        let (ctx, names) = (Arc::clone(&shared), Arc::clone(&names));
        lua.create_function(move |_, (id, slot, name, value): (f64, f64, f64, Value)| {
            write(
                &ctx,
                &names,
                id as InstanceId,
                slot as u32,
                name as u32,
                &value,
            )
        })?
    };
    let slow_fn = {
        let (ctx, names) = (Arc::clone(&shared), Arc::clone(&names));
        lua.create_function(
            move |lua, (op, handle, key, value): (u8, Table, Value, Value)| {
                slow(lua, &ctx, &names, op, &handle, &key, &value)
            },
        )?
    };
    let fast = Box::new(Fast {
        ctx: Arc::clone(&shared),
        names: Arc::clone(&names),
    });
    let fast_pointer = mlua::LightUserData(&*fast as *const Fast as *mut std::ffi::c_void);
    lua.set_app_data(FastKit(fast));
    let accessors_fn = lua.create_function(
        |lua,
         (names, id, slot, fast, read, write, slow): (
            Table,
            Table,
            f64,
            mlua::LightUserData,
            Function,
            Function,
            Function,
        )| {
            // SAFETY: each closure takes the six values pushed before it as its
            // upvalues, in the order `UP_*` names them.
            let index: Function = unsafe {
                lua.exec_raw((&names, &id, slot, fast, &read, &slow), |state| {
                    mlua::ffi::lua_pushcclosurek(
                        state,
                        handle_index,
                        c"ComponentHandle.__index".as_ptr(),
                        6,
                        None,
                    );
                })?
            };
            let newindex: Function = unsafe {
                lua.exec_raw((&names, &id, slot, fast, &write, &slow), |state| {
                    mlua::ffi::lua_pushcclosurek(
                        state,
                        handle_newindex,
                        c"ComponentHandle.__newindex".as_ptr(),
                        6,
                        None,
                    );
                })?
            };
            Ok((index, newindex))
        },
    )?;
    let (marker, cache, lua_names, get, set, handle, fill, keys): (
        Table,
        Table,
        Table,
        Function,
        Function,
        Function,
        Function,
        Table,
    ) = lua.load(ASTRA).set_name("=ComponentHandle").call((
        read_fn,
        write_fn,
        slow_fn,
        accessors_fn,
        fast_pointer,
    ))?;
    lua.set_named_registry_value(KIT, &marker)?;
    lua.set_named_registry_value("asterune_component_handle_get", &get)?;
    lua.set_named_registry_value("asterune_component_handle_set", &set)?;
    lua.set_named_registry_value("asterune_component_handle_names", &lua_names)?;
    lua.set_named_registry_value("asterune_component_handle_keys", &keys)?;
    let _ = cache;
    lua.set_app_data(Stored {
        names: Arc::clone(&names),
        handle: handle.clone(),
        fill: fill.clone(),
        lua_names: lua_names.clone(),
    });
    Ok((names, lua_names, handle, fill))
}

struct Fast {
    ctx: Arc<Ctx>,
    names: Arc<NamesCell>,
}

struct FastKit(#[allow(dead_code)] Box<Fast>);

enum Plain {
    Number(f64),
    Vector([f32; 3]),
    Bool(bool),
    Text(String),
}

fn read_plain(fast: &Fast, id: InstanceId, slot: u32, name: u32) -> Option<Plain> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let parallel = phase::in_parallel();
        fast.ctx.world.with_read(|world| {
            let arena = world.instances();
            let mut names = fast.names.0.try_borrow_mut().ok()?;
            let (key, _, index) = names.resolve(arena, slot, name).ok()?;
            let row = arena
                .readable_slot(id)
                .and_then(|slot| arena.components().typed_row(key, slot))?;
            let value = match arena.components().column(key, index)? {
                Column::Number(values) => Plain::Number(values[row]),
                Column::Vector3(values) => Plain::Vector(values[row].to_array()),
                Column::Bool(values) => Plain::Bool(values[row]),
                Column::Text(values) => Plain::Text(values[row].clone()),
                _ => return None,
            };
            if parallel && super::recorded::recorded_value(key, row as u32, index as u8).is_some() {
                return None;
            }
            tracking::note_read(key);
            Some(value)
        })
    }))
    .ok()
    .flatten()
}

unsafe fn push_plain(state: *mut mlua::ffi::lua_State, value: Plain) {
    // SAFETY: each pushes one slot onto the running state's stack.
    unsafe {
        match value {
            Plain::Number(number) => mlua::ffi::lua_pushnumber(state, number),
            Plain::Vector([x, y, z]) => mlua::ffi::lua_pushvector(state, x, y, z),
            Plain::Bool(value) => mlua::ffi::lua_pushboolean(state, std::ffi::c_int::from(value)),
            Plain::Text(text) => {
                mlua::ffi::lua_pushlstring_(state, text.as_ptr().cast(), text.len())
            }
        }
    }
}

unsafe fn write_plain(
    state: *mut mlua::ffi::lua_State,
    fast: &Fast,
    id: InstanceId,
    slot: u32,
    name: u32,
    value: std::ffi::c_int,
) -> bool {
    // SAFETY: a value of the running call, read with the raw API.
    let plain = unsafe {
        match mlua::ffi::lua_type(state, value) {
            mlua::ffi::LUA_TNUMBER => {
                Plain::Number(mlua::ffi::lua_tonumberx(state, value, std::ptr::null_mut()))
            }
            mlua::ffi::LUA_TVECTOR => {
                let vector = mlua::ffi::lua_tovector(state, value);
                if vector.is_null() {
                    return false;
                }
                Plain::Vector([*vector, *vector.add(1), *vector.add(2)])
            }
            mlua::ffi::LUA_TBOOLEAN => Plain::Bool(mlua::ffi::lua_toboolean(state, value) != 0),
            _ => return false,
        }
    };
    let wrote = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let clamp = |ty: &FieldType| match (ty, &plain) {
            (FieldType::Number { min, max, .. }, Plain::Number(number)) if number.is_finite() => {
                let number = min.map_or(*number, |min| number.max(min));
                Some(FieldValue::Float(max.map_or(number, |max| number.min(max))))
            }
            (FieldType::Vector3, Plain::Vector(vector)) => Some(FieldValue::Vector3(*vector)),
            (FieldType::Boolean, Plain::Bool(value)) => Some(FieldValue::Bool(*value)),
            _ => None,
        };
        if phase::in_parallel() {
            return fast.ctx.world.with_read(|world| {
                let arena = world.instances();
                let mut names = fast.names.0.try_borrow_mut().ok()?;
                let (key, def, index) = names.resolve(arena, slot, name).ok()?;
                let value = clamp(&def.fields[index].ty)?;
                let row = arena
                    .readable_slot(id)
                    .and_then(|slot| arena.components().typed_row(key, slot))?;
                super::recorded::record(id, key, row as u32, index as u8, value);
                tracking::note_write(id, key, index as u8);
                Some(())
            });
        }
        let mut world = fast.ctx.world.try_borrow_mut()?;
        let arena = world.instances_mut();
        let mut names = fast.names.0.try_borrow_mut().ok()?;
        let (key, def, index) = names.resolve(arena, slot, name).ok()?;
        let value = clamp(&def.fields[index].ty)?;
        arena
            .set_checked_component_field(id, key, index, &value)
            .ok()?;
        tracking::note_write(id, key, index as u8);
        Some(())
    }));
    matches!(wrote, Ok(Some(())))
}

const UP_NAMES: std::ffi::c_int = mlua::ffi::lua_upvalueindex(1);
const UP_ID: std::ffi::c_int = mlua::ffi::lua_upvalueindex(2);
const UP_SLOT: std::ffi::c_int = mlua::ffi::lua_upvalueindex(3);
const UP_FAST: std::ffi::c_int = mlua::ffi::lua_upvalueindex(4);
const UP_ORDINARY: std::ffi::c_int = mlua::ffi::lua_upvalueindex(5);
const UP_SLOW: std::ffi::c_int = mlua::ffi::lua_upvalueindex(6);

unsafe fn accessed(state: *mut mlua::ffi::lua_State) -> Option<(f64, f64)> {
    use mlua::ffi;
    // SAFETY: the accessor's own arguments and upvalues; two slots pushed and
    // popped again.
    unsafe {
        ffi::lua_pushvalue(state, 2);
        if ffi::lua_rawget(state, UP_NAMES) == ffi::LUA_TNIL {
            ffi::lua_pop(state, 1);
            return None;
        }
        let name = ffi::lua_tonumberx(state, -1, std::ptr::null_mut());
        ffi::lua_pop(state, 1);
        ffi::lua_pushvalue(state, UP_ID);
        ffi::lua_rawget(state, 1);
        let id = ffi::lua_tonumberx(state, -1, std::ptr::null_mut());
        ffi::lua_pop(state, 1);
        Some((id, name))
    }
}

unsafe extern "C-unwind" fn handle_index(state: *mut mlua::ffi::lua_State) -> std::ffi::c_int {
    use mlua::ffi;
    // SAFETY: called by the VM as a metamethod, with the upvalues `accessors`
    // gave it; `UP_FAST` is the boxed `Fast` in the state's app data.
    unsafe {
        let Some((id, name)) = accessed(state) else {
            ffi::lua_pushvalue(state, UP_SLOW);
            ffi::lua_pushnumber(state, 1.0);
            ffi::lua_pushvalue(state, 1);
            ffi::lua_pushvalue(state, 2);
            ffi::lua_call(state, 3, 1);
            return 1;
        };
        let slot = ffi::lua_tonumberx(state, UP_SLOT, std::ptr::null_mut());
        if let Some(fast) = (ffi::lua_touserdata(state, UP_FAST) as *const Fast).as_ref()
            && let Some(value) = read_plain(fast, id as InstanceId, slot as u32, name as u32)
        {
            push_plain(state, value);
            return 1;
        }
        ffi::lua_pushvalue(state, UP_ORDINARY);
        ffi::lua_pushnumber(state, id);
        ffi::lua_pushnumber(state, slot);
        ffi::lua_pushnumber(state, name);
        ffi::lua_call(state, 3, 1);
        1
    }
}

unsafe extern "C-unwind" fn handle_newindex(state: *mut mlua::ffi::lua_State) -> std::ffi::c_int {
    use mlua::ffi;
    // SAFETY: as `handle_index`.
    unsafe {
        let Some((id, name)) = accessed(state) else {
            ffi::lua_pushvalue(state, UP_SLOW);
            ffi::lua_pushnumber(state, 2.0);
            ffi::lua_pushvalue(state, 1);
            ffi::lua_pushvalue(state, 2);
            ffi::lua_pushvalue(state, 3);
            ffi::lua_call(state, 4, 0);
            return 0;
        };
        let slot = ffi::lua_tonumberx(state, UP_SLOT, std::ptr::null_mut());
        if let Some(fast) = (ffi::lua_touserdata(state, UP_FAST) as *const Fast).as_ref()
            && write_plain(state, fast, id as InstanceId, slot as u32, name as u32, 3)
        {
            return 0;
        }
        ffi::lua_pushvalue(state, UP_ORDINARY);
        ffi::lua_pushnumber(state, id);
        ffi::lua_pushnumber(state, slot);
        ffi::lua_pushnumber(state, name);
        ffi::lua_pushvalue(state, 3);
        ffi::lua_call(state, 4, 0);
        0
    }
}

fn slow(
    lua: &Lua,
    ctx: &Ctx,
    names: &NamesCell,
    op: u8,
    handle: &Table,
    key: &Value,
    value: &Value,
) -> mlua::Result<Value> {
    let (id, slot) = parts(lua, handle)?;
    let component = Arc::clone(&names.lock().slots[slot as usize].name);
    match op {
        1 | 2 => {
            let Value::String(key) = key else {
                return Err(mlua::Error::runtime(format!(
                    "{component}'s fields are named, and this was indexed with a {}",
                    lua_type_name(key)
                )));
            };
            let key = key.to_str()?.to_string();
            match (op, key.as_str()) {
                (1, "Instance") => return instance_value(lua, ctx, id),
                (1, "Get") => return lua.named_registry_value("asterune_component_handle_get"),
                (1, "Set") => return lua.named_registry_value("asterune_component_handle_set"),
                (2, "Instance" | "Get" | "Set") => {
                    return Err(mlua::Error::runtime(format!(
                        "{key} cannot be assigned on a component handle: it is the handle's own \
                         (handle.Instance, handle:Get(), handle:Set(t))"
                    )));
                }
                _ => {}
            }
            let name = names.lock().field(&key);
            let lua_names: Table = lua.named_registry_value("asterune_component_handle_names")?;
            lua_names.raw_set(key.as_str(), name)?;
            if op == 1 {
                read(ctx, lua, names, id, slot, name)
            } else {
                write(ctx, names, id, slot, name, value).map(|()| Value::Nil)
            }
        }
        3 => {
            let world = ctx.world.borrow();
            let instance = instance_name(world.instances(), id);
            Ok(Value::String(
                lua.create_string(format!("{component} of {instance}"))?,
            ))
        }
        4 => Err(mlua::Error::runtime(format!(
            "a component handle cannot be iterated: use {component}'s fields by name, or \
             handle:Get() for a table of them"
        ))),
        5 => get_row(ctx, lua, names, handle).map(Value::Table),
        6 => {
            let Value::Table(values) = key else {
                return Err(mlua::Error::runtime(format!(
                    "Set takes a table of {component}'s fields: handle:Set({{ Current = 50 }}), \
                     got a {}",
                    lua_type_name(key)
                )));
            };
            set_row(ctx, lua, names, handle, values).map(|()| Value::Nil)
        }
        _ => unreachable!("the Astra side asks for ops 1 to 6"),
    }
}

pub(crate) fn handle_value(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
    name: &Arc<str>,
) -> mlua::Result<Value> {
    let (names, _, handle, _) = kit(lua, ctx)?;
    let slot = names.lock().slot(name);
    handle.call::<Value>((id as f64, slot))
}

pub(crate) fn fill_handles(
    lua: &Lua,
    ctx: &Ctx,
    column: &Table,
    ids: &Table,
    name: &Arc<str>,
) -> mlua::Result<()> {
    let (names, _, _, fill) = kit(lua, ctx)?;
    let slot = names.lock().slot(name);
    fill.call::<()>((column, ids, slot))
}

pub(crate) fn is_handle(lua: &Lua, value: &Value) -> bool {
    let Value::Table(table) = value else {
        return false;
    };
    let Some(meta) = table.metatable() else {
        return false;
    };
    let Ok(Value::Table(marker)) = meta.raw_get::<Value>("__asterune_handle") else {
        return false;
    };
    matches!(
        lua.named_registry_value::<Value>(KIT),
        Ok(Value::Table(ours)) if ours == marker
    )
}

pub(crate) fn looks_like_handle(value: &Value) -> bool {
    let Value::Table(table) = value else {
        return false;
    };
    table.metatable().is_some_and(|meta| {
        matches!(
            meta.raw_get::<Value>("__asterune_handle"),
            Ok(Value::Table(_))
        )
    })
}

pub(crate) fn handle_parts(lua: &Lua, ctx: &Ctx, value: &Value) -> Option<(InstanceId, Arc<str>)> {
    let Value::Table(table) = value else {
        return None;
    };
    let (id, slot) = parts(lua, table).ok()?;
    let (names, _, _, _) = kit(lua, ctx).ok()?;
    let name = Arc::clone(&names.lock().slots.get(slot as usize)?.name);
    Some((id, name))
}
