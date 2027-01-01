use std::sync::Arc;

use mlua::{Function, Lua, MetaMethod, MultiValue, Table, UserData, UserDataMethods, Value};

use super::api::{LuaComponentDef, component_name, error, shared_ctx};
use super::handle::fill_handles;
use super::values::lua_type_name;
use crate::api;
use crate::instance::ecs::{ComponentKey, Query, QueryError, RemovedReader};
use crate::instance::{InstanceArena, InstanceId};
use crate::phase;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree;
use crate::scripting::instances::tree::{InstanceRef, instance_value};
use crate::scripting::systems::tracking;

#[derive(Clone, Debug, Default)]
struct Spec {
    terms: Vec<Arc<str>>,
    with: Vec<Arc<str>>,
    without: Vec<Arc<str>>,
    with_tags: Vec<String>,
    without_tags: Vec<String>,
    class: Option<String>,
    added: Vec<Arc<str>>,
    changed: Vec<Arc<str>>,
    within: Option<InstanceId>,
    up: Vec<Arc<str>>,
}

impl Spec {
    fn names(&self) -> impl Iterator<Item = &Arc<str>> {
        self.terms
            .iter()
            .chain(&self.with)
            .chain(&self.without)
            .chain(&self.added)
            .chain(&self.changed)
            .chain(&self.up)
    }

    fn describe(&self) -> String {
        let join = |names: &[Arc<str>]| {
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut text = format!("Query({})", join(&self.terms));
        let components_and_tags = |components: &[Arc<str>], tags: &[String]| {
            components
                .iter()
                .map(|name| name.to_string())
                .chain(tags.iter().map(|tag| format!("{tag:?}")))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if !self.with.is_empty() || !self.with_tags.is_empty() {
            text += &format!(
                ":with({})",
                components_and_tags(&self.with, &self.with_tags)
            );
        }
        if !self.without.is_empty() || !self.without_tags.is_empty() {
            text += &format!(
                ":without({})",
                components_and_tags(&self.without, &self.without_tags)
            );
        }
        if let Some(class) = &self.class {
            text += &format!(":isA({class:?})");
        }
        for name in &self.added {
            text += &format!(":added({name})");
        }
        for name in &self.changed {
            text += &format!(":changed({name})");
        }
        if let Some(ancestor) = self.within {
            text += &format!(":within(instance {ancestor})");
        }
        for name in &self.up {
            text += &format!(":up({name})");
        }
        text
    }
}

struct Built {
    store: u64,
    keys: Vec<Option<ComponentKey>>,
    empty: bool,
    query: Query,
}

struct Mirror {
    store: u64,
    generation: u64,
    ids: Vec<InstanceId>,
    instances: Table,
    columns: Vec<Table>,
    sequence: Table,
}

struct Removed {
    store: u64,
    readers: Vec<RemovedReader>,
}

pub(crate) struct LuaQuery {
    ctx: Arc<Ctx>,
    spec: Arc<Spec>,
    built: Option<Built>,
    mirror: Option<Mirror>,
    removed: Option<Removed>,
}

impl LuaQuery {
    fn new(ctx: Arc<Ctx>, spec: Spec) -> Self {
        let mut query = Self {
            ctx,
            spec: Arc::new(spec),
            built: None,
            mirror: None,
            removed: None,
        };
        let world = query.ctx.world.borrow();
        query.removed = Some(removed_readers(&query.spec, world.instances()));
        drop(world);
        query
    }

    fn derive(&self, change: impl FnOnce(&mut Spec)) -> Self {
        let mut spec = (*self.spec).clone();
        change(&mut spec);
        Self::new(Arc::clone(&self.ctx), spec)
    }

    fn built(&mut self, arena: &InstanceArena) -> &mut Built {
        let store = arena.components();
        let keys: Vec<Option<ComponentKey>> =
            self.spec.names().map(|name| store.key(name)).collect();
        let stale = self
            .built
            .as_ref()
            .is_none_or(|built| built.store != store.store_id() || built.keys != keys);
        if stale {
            let spec = &self.spec;
            let mut at = 0;
            let mut next = |count: usize| {
                let slice = keys[at..at + count].to_vec();
                at += count;
                slice
            };
            let terms = next(spec.terms.len());
            let with = next(spec.with.len());
            let without = next(spec.without.len());
            let added = next(spec.added.len());
            let changed = next(spec.changed.len());
            let up = next(spec.up.len());
            let required = terms
                .iter()
                .chain(&with)
                .chain(&added)
                .chain(&changed)
                .chain(&up);
            let empty = required.clone().any(Option::is_none);
            let mut query = Query::new(terms.iter().flatten().copied());
            for key in with.iter().flatten() {
                query = query.with(*key);
            }
            for key in without.iter().flatten() {
                query = query.without(*key);
            }
            for tag in &spec.with_tags {
                query = query.with_tag(tag);
            }
            for tag in &spec.without_tags {
                query = query.without_tag(tag);
            }
            if let Some(class) = &spec.class {
                query = query.is_a(class);
            }
            for key in added.iter().flatten() {
                query = query.added(*key);
            }
            for key in changed.iter().flatten() {
                query = query.changed(*key);
            }
            if let Some(ancestor) = spec.within {
                query = query.within(ancestor);
            }
            for key in up.iter().flatten() {
                query = query.up(*key);
            }
            self.built = Some(Built {
                store: store.store_id(),
                keys,
                empty,
                query,
            });
        }
        self.built.as_mut().expect("just built")
    }
}

fn removed_readers(spec: &Spec, arena: &InstanceArena) -> Removed {
    let store = arena.components();
    Removed {
        store: store.store_id(),
        readers: spec
            .terms
            .iter()
            .filter_map(|name| store.key(name))
            .map(|key| RemovedReader::starting_now(key, arena))
            .collect(),
    }
}

struct Started {
    positions: Option<Vec<u32>>,
    count: usize,
}

fn query_error(error: QueryError) -> mlua::Error {
    mlua::Error::runtime(error)
}

fn start(lua: &Lua, this: &mut LuaQuery) -> mlua::Result<(Started, Table, Vec<Table>, Table)> {
    let ctx = Arc::clone(&this.ctx);
    let world = ctx.world.borrow();
    let arena = world.instances();
    let store_id = arena.components().store_id();
    let read = this.spec.terms.len() + this.spec.with.len();
    let up_count = this.spec.up.len();
    let (empty, positions, generation, count) = {
        let built = this.built(arena);
        let empty = built.empty;
        let filtered = built.query.filtered();
        let iter = built.query.iter(arena).map_err(query_error)?;
        let positions = if empty {
            Some(Vec::new())
        } else if filtered {
            Some(iter.map(|row| row.position as u32).collect::<Vec<_>>())
        } else {
            None
        };
        let generation = built.query.generation();
        let matched = if empty {
            0
        } else {
            built.query.matched().len()
        };
        for key in built.keys.iter().take(read).flatten() {
            tracking::note_read(*key);
        }
        for key in built.keys.iter().rev().take(up_count).flatten() {
            tracking::note_read(*key);
        }
        let count = positions.as_ref().map_or(matched, Vec::len);
        tracking::note_rows(count);
        (empty, positions, generation, count)
    };

    if let Some(mirror) = &this.mirror
        && mirror.store == store_id
        && mirror.generation == generation
    {
        return Ok((
            Started { positions, count },
            mirror.instances.clone(),
            mirror.columns.clone(),
            mirror.sequence.clone(),
        ));
    }
    let (ids, up_ids): (Vec<InstanceId>, Vec<InstanceId>) = match &this.built {
        Some(built) if !empty => (
            built.query.matched().to_vec(),
            built.query.matched_up().to_vec(),
        ),
        _ => (Vec::new(), Vec::new()),
    };
    drop(world);
    let old = this.mirror.take();
    let terms = &this.spec.terms;
    let instances = lua.create_table_with_capacity(ids.len(), 0)?;
    let mut cursor = 0usize;
    for (at, id) in ids.iter().enumerate() {
        let kept = old.as_ref().and_then(|old| {
            while cursor < old.ids.len() && old.ids[cursor] < *id {
                cursor += 1;
            }
            (cursor < old.ids.len() && old.ids[cursor] == *id).then_some((old, cursor + 1))
        });
        let instance = match kept {
            Some((old, from)) => old.instances.raw_get::<Value>(from)?,
            None => instance_value(lua, &ctx, *id)?,
        };
        instances.raw_set(at + 1, instance)?;
    }
    let id_numbers = lua.create_sequence_from(ids.iter().map(|id| *id as f64))?;
    let mut columns: Vec<Table> = terms
        .iter()
        .map(|name| {
            let column = lua.create_table_with_capacity(ids.len(), 0)?;
            fill_handles(lua, &ctx, &column, &id_numbers, name)?;
            Ok(column)
        })
        .collect::<mlua::Result<_>>()?;
    for (term, name) in this.spec.up.iter().enumerate() {
        let ancestors =
            lua.create_sequence_from((0..ids.len()).map(|at| up_ids[at * up_count + term] as f64))?;
        let column = lua.create_table_with_capacity(ids.len(), 0)?;
        fill_handles(lua, &ctx, &column, &ancestors, name)?;
        columns.push(column);
    }
    let sequence = lua.create_sequence_from(columns.iter().cloned())?;
    this.mirror = Some(Mirror {
        store: store_id,
        generation,
        ids,
        instances: instances.clone(),
        columns: columns.clone(),
        sequence: sequence.clone(),
    });
    Ok((Started { positions, count }, instances, columns, sequence))
}

fn iterate(lua: &Lua) -> mlua::Result<Function> {
    const KEY: &str = "asterune_query_iterate";
    if let Ok(existing) = lua.named_registry_value::<Function>(KEY) {
        return Ok(existing);
    }
    let function = lua
        .load(
            r#"
local instances, columns, positions = ...
local n = #columns
local i = 0
local a, b, c = columns[1], columns[2], columns[3]
if positions == nil then
    if n == 0 then
        return function()
            i += 1
            return instances[i]
        end
    elseif n == 1 then
        return function()
            i += 1
            return instances[i], a[i]
        end
    elseif n == 2 then
        return function()
            i += 1
            return instances[i], a[i], b[i]
        end
    elseif n == 3 then
        return function()
            i += 1
            return instances[i], a[i], b[i], c[i]
        end
    end
    return function()
        i += 1
        local instance = instances[i]
        if instance == nil then
            return nil
        end
        local row = table.create(n)
        for t = 1, n do
            row[t] = columns[t][i]
        end
        return instance, table.unpack(row, 1, n)
    end
end
if n == 0 then
    return function()
        i += 1
        local k = positions[i]
        if k == nil then
            return nil
        end
        return instances[k]
    end
elseif n == 1 then
    return function()
        i += 1
        local k = positions[i]
        if k == nil then
            return nil
        end
        return instances[k], a[k]
    end
elseif n == 2 then
    return function()
        i += 1
        local k = positions[i]
        if k == nil then
            return nil
        end
        return instances[k], a[k], b[k]
    end
end
return function()
    i += 1
    local k = positions[i]
    if k == nil then
        return nil
    end
    local row = table.create(n)
    for t = 1, n do
        row[t] = columns[t][k]
    end
    return instances[k], table.unpack(row, 1, n)
end
"#,
        )
        .set_name("=Query")
        .into_function()?;
    lua.set_named_registry_value(KEY, &function)?;
    Ok(function)
}

fn positions_table(lua: &Lua, positions: &Option<Vec<u32>>) -> mlua::Result<Value> {
    match positions {
        None => Ok(Value::Nil),
        Some(positions) => {
            let table = lua.create_table_with_capacity(positions.len(), 0)?;
            for (at, position) in positions.iter().enumerate() {
                table.raw_set(at + 1, position + 1)?;
            }
            Ok(Value::Table(table))
        }
    }
}

fn component_term(ctx: &Ctx, value: &Value, member: &str) -> mlua::Result<Arc<str>> {
    let name = component_name(value, member)?;
    if matches!(value, Value::String(_)) {
        if !phase::in_parallel() {
            ctx.sync_component_definitions();
        }
        let world = ctx.world.borrow();
        let arena = world.instances();
        super::api::defined(arena, &name).map_err(error)?;
    }
    Ok(name)
}

fn tags_and_components(
    member: &str,
    values: MultiValue,
) -> mlua::Result<(Vec<Arc<str>>, Vec<String>)> {
    let mut components = Vec::new();
    let mut tags = Vec::new();
    for value in values {
        match &value {
            Value::String(tag) => tags.push(tag.to_str()?.to_string()),
            Value::UserData(data) if data.is::<LuaComponentDef>() => {
                components.push(Arc::clone(&data.borrow::<LuaComponentDef>()?.name));
            }
            other => {
                return Err(mlua::Error::runtime(format!(
                    "{member} takes tags as strings (\"Enemy\") and components as their \
                     definitions (require(game.Shared.Components.Vitality)), got a {}",
                    lua_type_name(other)
                )));
            }
        }
    }
    Ok((components, tags))
}

fn row_values(instances: &Table, columns: &[Table], position: usize) -> mlua::Result<MultiValue> {
    let mut values = Vec::with_capacity(columns.len() + 1);
    values.push(instances.raw_get::<Value>(position)?);
    for column in columns {
        values.push(column.raw_get::<Value>(position)?);
    }
    Ok(MultiValue::from_vec(values))
}

impl UserData for LuaQuery {
    fn add_fields<F: mlua::UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Query");
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("with", |_, this, values: MultiValue| {
            let (components, tags) = tags_and_components("with", values)?;
            Ok(this.derive(|spec| {
                spec.with.extend(components);
                spec.with_tags.extend(tags);
            }))
        });
        methods.add_method("without", |_, this, values: MultiValue| {
            let (components, tags) = tags_and_components("without", values)?;
            Ok(this.derive(|spec| {
                spec.without.extend(components);
                spec.without_tags.extend(tags);
            }))
        });
        methods.add_method("isA", |_, this, class: Value| {
            let Value::String(class) = &class else {
                return Err(mlua::Error::runtime(format!(
                    "isA expects a class name such as \"Object\" or \"Folder\", got a {}",
                    lua_type_name(&class)
                )));
            };
            let class = class.to_str()?.to_string();
            if api::class_by_name(&class).is_none() {
                return Err(mlua::Error::runtime(format!(
                    "isA expects a class name such as \"Object\" or \"Folder\", and there is no \
                     class named {class:?}"
                )));
            }
            Ok(this.derive(|spec| spec.class = Some(class)))
        });
        methods.add_method("within", |_, this, value: Value| {
            let ancestor = match tree::instance_ref(&value) {
                InstanceRef::Id(id) => id,
                _ => {
                    return Err(mlua::Error::runtime(format!(
                        "within expects the Instance whose descendants the query finds \
                         (world.Arena), got a {}",
                        lua_type_name(&value)
                    )));
                }
            };
            Ok(this.derive(|spec| spec.within = Some(ancestor)))
        });
        methods.add_method("up", |_, this, value: Value| {
            let name = component_term(&this.ctx, &value, "up")?;
            Ok(this.derive(|spec| spec.up.push(name)))
        });
        methods.add_method("added", |_, this, value: Value| {
            let name = component_term(&this.ctx, &value, "added")?;
            Ok(this.derive(|spec| spec.added.push(name)))
        });
        methods.add_method("changed", |_, this, value: Value| {
            let name = component_term(&this.ctx, &value, "changed")?;
            Ok(this.derive(|spec| spec.changed.push(name)))
        });
        methods.add_method_mut("removed", |lua, this, ()| {
            if this.spec.terms.is_empty() {
                return Err(mlua::Error::runtime(
                    "removed() lists the instances that lost one of the query's components, and \
                     this query has none: Query.new(Vitality):removed()",
                ));
            }
            let (ids, complete) = {
                let world = this.ctx.world.borrow();
                let arena = world.instances();
                let store = arena.components().store_id();
                let stale = this
                    .removed
                    .as_ref()
                    .is_none_or(|removed| removed.store != store);
                let mut complete = true;
                if stale {
                    this.removed = Some(removed_readers(&this.spec, arena));
                    complete = false;
                }
                let removed = this.removed.as_mut().expect("just made");
                let mut ids = Vec::new();
                for reader in &mut removed.readers {
                    match reader.read(arena) {
                        Ok(found) => ids.extend(found),
                        Err(_) => complete = false,
                    }
                }
                ids.sort_unstable();
                ids.dedup();
                (ids, complete)
            };
            let list = lua.create_table_with_capacity(ids.len(), 0)?;
            for id in ids {
                list.raw_push(instance_value(lua, &this.ctx, id)?)?;
            }
            Ok((list, complete))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(this.spec.describe()));
        Self::add_iteration_members(methods);
    }
}

pub(crate) fn install_query_global(lua: &Lua, globals: &Table, ctx: &Ctx) -> mlua::Result<()> {
    let ctx = ctx.clone();
    let query = lua.create_table()?;
    query.set(
        "new",
        lua.create_function(move |lua, terms: MultiValue| {
            let mut names = Vec::new();
            for term in terms {
                names.push(component_term(&ctx, &term, "Query.new")?);
            }
            Ok(LuaQuery::new(
                shared_ctx(lua, &ctx),
                Spec {
                    terms: names,
                    ..Spec::default()
                },
            ))
        })?,
    )?;
    query.set_readonly(true);
    globals.set("Query", query)
}

impl LuaQuery {
    fn add_iteration_members<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("count", |lua, this, ()| {
            let (started, ..) = start(lua, this)?;
            Ok(started.count)
        });
        methods.add_method_mut("first", |lua, this, ()| {
            let (started, instances, columns, _) = start(lua, this)?;
            let position = match &started.positions {
                Some(positions) => positions.first().map(|position| *position as usize + 1),
                None => (started.count > 0).then_some(1),
            };
            match position {
                Some(position) => row_values(&instances, &columns, position),
                None => Ok(MultiValue::from_vec(vec![Value::Nil])),
            }
        });
        methods.add_method_mut("collect", |lua, this, ()| {
            let (started, instances, ..) = start(lua, this)?;
            let list = lua.create_table_with_capacity(started.count, 0)?;
            match &started.positions {
                Some(positions) => {
                    for position in positions {
                        list.raw_push(instances.raw_get::<Value>(*position as usize + 1)?)?;
                    }
                }
                None => {
                    for position in 1..=started.count {
                        list.raw_push(instances.raw_get::<Value>(position)?)?;
                    }
                }
            }
            Ok(list)
        });
        methods.add_meta_method_mut(MetaMethod::Iter, |lua, this, ()| {
            let (started, instances, _, columns) = start(lua, this)?;
            let next: Function = iterate(lua)?.call((
                instances,
                columns,
                positions_table(lua, &started.positions)?,
            ))?;
            Ok(next)
        });
    }
}
