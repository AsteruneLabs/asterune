use mlua::{IntoLua, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::InstanceId;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::{instance_value, tree_instance_reference};
use crate::scripting::objects::enums::material_enum_item;
use crate::scripting::objects::object::LuaObject;
use crate::scripting::services::world::LuaWorld;
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::spatial::LuaVec3;
use crate::shared_state::Shared;
use crate::world::{QueryFilterType, WorldQueryFilter, WorldRaycastHit};

#[derive(Clone)]
pub(crate) struct LuaRaycastParams {
    pub(crate) ctx: Ctx,
    pub(crate) filter: Shared<WorldQueryFilter>,
}

#[derive(Clone)]
pub(crate) struct LuaOverlapParams {
    pub(crate) ctx: Ctx,
    pub(crate) filter: Shared<WorldQueryFilter>,
}

impl mlua::FromLua for LuaRaycastParams {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(value.borrow::<LuaRaycastParams>()?.clone()),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "RaycastParams".to_owned(),
                message: None,
            }),
        }
    }
}

impl mlua::FromLua for LuaOverlapParams {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(value.borrow::<LuaOverlapParams>()?.clone()),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "OverlapParams".to_owned(),
                message: None,
            }),
        }
    }
}

fn raycast_filter_type(value: &LuaEnumItem) -> mlua::Result<QueryFilterType> {
    if value.enum_type != "RaycastFilterType" {
        return Err(mlua::Error::runtime("expected Enum.RaycastFilterType"));
    }
    Ok(match value.value {
        0 => QueryFilterType::Exclude,
        1 => QueryFilterType::Include,
        _ => {
            return Err(mlua::Error::runtime("expected Enum.RaycastFilterType"));
        }
    })
}

fn raycast_filter_type_item(value: QueryFilterType) -> LuaEnumItem {
    match value {
        QueryFilterType::Exclude => LuaEnumItem {
            enum_type: "RaycastFilterType",
            name: "Exclude",
            value: 0,
        },
        QueryFilterType::Include => LuaEnumItem {
            enum_type: "RaycastFilterType",
            name: "Include",
            value: 1,
        },
    }
}

pub(crate) fn filter_instance_list(ctx: &Ctx, value: Value) -> mlua::Result<Vec<InstanceId>> {
    let mut ids = Vec::new();
    match value {
        Value::Nil => {}
        Value::Table(items) => {
            for entry in items.sequence_values::<Value>() {
                let entry = entry?;
                let id = tree_instance_reference(entry.clone())?.or_else(|| match &entry {
                    Value::UserData(data) => data
                        .borrow::<LuaObject>()
                        .ok()
                        .map(|part| part.id)
                        .or_else(|| {
                            data.is::<LuaWorld>()
                                .then(|| ctx.world.borrow().world_root_id())
                        }),
                    _ => None,
                });
                match id {
                    Some(id) => ids.push(id),
                    None => {
                        return Err(mlua::Error::runtime(
                            "FilterDescendantsInstances expects an array of Instances",
                        ));
                    }
                }
            }
        }
        _ => {
            return Err(mlua::Error::runtime(
                "FilterDescendantsInstances expects an array of Instances",
            ));
        }
    }
    Ok(ids)
}

fn filter_list_table(lua: &Lua, ctx: &Ctx, ids: &[InstanceId]) -> mlua::Result<mlua::Table> {
    let table = lua.create_table()?;
    for id in ids {
        if ctx.world.borrow().node(*id).is_some() {
            table.push(instance_value(lua, ctx, *id)?)?;
        }
    }
    Ok(table)
}

fn add_query_params_fields<F: UserDataFields<T>, T: QueryParamsHandle>(fields: &mut F) {
    fields.add_field_method_get("FilterDescendantsInstances", |lua, this| {
        let ids = this.filter().borrow().filter_descendants.clone();
        filter_list_table(lua, this.params_ctx(), &ids)
    });
    fields.add_field_method_set("FilterDescendantsInstances", |_, this, value: Value| {
        let ids = filter_instance_list(this.params_ctx(), value)?;
        this.filter().borrow_mut().filter_descendants = ids;
        Ok(())
    });
    fields.add_field_method_get("FilterType", |_, this| {
        Ok(raycast_filter_type_item(this.filter().borrow().filter_type))
    });
    fields.add_field_method_set("FilterType", |_, this, value: LuaEnumItem| {
        this.filter().borrow_mut().filter_type = raycast_filter_type(&value)?;
        Ok(())
    });
    fields.add_field_method_get("CollisionGroup", |_, this| {
        Ok(this.filter().borrow().collision_group.clone())
    });
    fields.add_field_method_set("CollisionGroup", |_, this, value: String| {
        this.filter().borrow_mut().collision_group = if value.is_empty() {
            "Default".to_owned()
        } else {
            value
        };
        Ok(())
    });
    fields.add_field_method_get("RespectCanCollide", |_, this| {
        Ok(this.filter().borrow().respect_can_collide)
    });
    fields.add_field_method_set("RespectCanCollide", |_, this, value: bool| {
        this.filter().borrow_mut().respect_can_collide = value;
        Ok(())
    });
    fields.add_field_method_get("BruteForceAllSlow", |_, this| {
        Ok(this.filter().borrow().bruteforce_all_slow)
    });
    fields.add_field_method_set("BruteForceAllSlow", |_, this, value: bool| {
        this.filter().borrow_mut().bruteforce_all_slow = value;
        Ok(())
    });
}

fn add_query_params_methods<M: UserDataMethods<T>, T: QueryParamsHandle>(methods: &mut M) {
    methods.add_method("AddToFilter", |lua, this, value: Value| {
        let list = match value {
            Value::Table(_) | Value::Nil => value,
            single => {
                let table = lua.create_table()?;
                table.push(single)?;
                Value::Table(table)
            }
        };
        let mut ids = filter_instance_list(this.params_ctx(), list)?;
        let filter = this.filter();
        let mut filter = filter.borrow_mut();
        ids.retain(|id| !filter.filter_descendants.contains(id));
        filter.filter_descendants.extend(ids);
        Ok(())
    });
    methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok(T::TYPE_NAME));
}

trait QueryParamsHandle: Sized + 'static {
    const TYPE_NAME: &'static str;
    fn filter(&self) -> &Shared<WorldQueryFilter>;
    fn params_ctx(&self) -> &Ctx;
}

impl QueryParamsHandle for LuaRaycastParams {
    const TYPE_NAME: &'static str = "RaycastParams";
    fn filter(&self) -> &Shared<WorldQueryFilter> {
        &self.filter
    }
    fn params_ctx(&self) -> &Ctx {
        &self.ctx
    }
}

impl QueryParamsHandle for LuaOverlapParams {
    const TYPE_NAME: &'static str = "OverlapParams";
    fn filter(&self) -> &Shared<WorldQueryFilter> {
        &self.filter
    }
    fn params_ctx(&self) -> &Ctx {
        &self.ctx
    }
}

impl UserData for LuaRaycastParams {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "RaycastParams");
        add_query_params_fields(fields);
        fields.add_field_method_get("IgnoreWater", |_, this| {
            Ok(this.filter.borrow().ignore_water)
        });
        fields.add_field_method_set("IgnoreWater", |_, this, value: bool| {
            this.filter.borrow_mut().ignore_water = value;
            Ok(())
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        add_query_params_methods(methods);
    }
}

impl UserData for LuaOverlapParams {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "OverlapParams");
        add_query_params_fields(fields);
        fields.add_field_method_get("MaxResults", |_, this| {
            Ok(this.filter.borrow().max_results as i64)
        });
        fields.add_field_method_set("MaxResults", |_, this, value: i64| {
            this.filter.borrow_mut().max_results = value.max(0) as usize;
            Ok(())
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        add_query_params_methods(methods);
    }
}

#[derive(Clone)]
pub(crate) struct LuaRaycastResult {
    pub(crate) ctx: Ctx,
    pub(crate) hit: WorldRaycastHit,
}

impl UserData for LuaRaycastResult {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "RaycastResult");
        fields.add_field_method_get("Instance", |lua, this| {
            instance_value(lua, &this.ctx, this.hit.instance)
        });
        fields.add_field_method_get("Body", |lua, this| match this.hit.body {
            Some(body) => instance_value(lua, &this.ctx, body),
            None => Ok(Value::Nil),
        });
        fields.add_field_method_get("Position", |_, this| Ok(LuaVec3(this.hit.position)));
        fields.add_field_method_get("Normal", |_, this| Ok(LuaVec3(this.hit.normal)));
        fields.add_field_method_get("Distance", |_, this| Ok(this.hit.distance));
        fields.add_field_method_get("Material", |_, this| {
            Ok(material_enum_item(this.hit.material))
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "RaycastResult({}, {:.3})",
                this.ctx
                    .world
                    .borrow()
                    .node(this.hit.instance)
                    .map(|node| node.name.clone())
                    .unwrap_or_default(),
                this.hit.distance
            ))
        });
    }
}

pub(crate) fn query_filter_arg(
    ctx: &Ctx,
    options: Option<Value>,
) -> mlua::Result<WorldQueryFilter> {
    let Some(options) = options else {
        return Ok(WorldQueryFilter::default());
    };
    match options {
        Value::Nil => Ok(WorldQueryFilter::default()),
        Value::UserData(data) => {
            if let Ok(params) = data.borrow::<LuaRaycastParams>() {
                return Ok(params.filter.borrow().clone());
            }
            if let Ok(params) = data.borrow::<LuaOverlapParams>() {
                return Ok(params.filter.borrow().clone());
            }
            Err(mlua::Error::runtime(
                "query options must be a RaycastParams, an OverlapParams, or a table",
            ))
        }
        Value::Table(table) => {
            let mut filter = WorldQueryFilter::default();
            let exclude: Value = table.get("Exclude")?;
            let include: Value = table.get("Include")?;
            match (exclude.is_nil(), include.is_nil()) {
                (false, false) => {
                    return Err(mlua::Error::runtime(
                        "query options name both Exclude and Include; a filter is one or the other",
                    ));
                }
                (false, true) => {
                    filter.filter_type = QueryFilterType::Exclude;
                    filter.filter_descendants = filter_instance_list(ctx, exclude)?;
                }
                (true, false) => {
                    filter.filter_type = QueryFilterType::Include;
                    filter.filter_descendants = filter_instance_list(ctx, include)?;
                }
                (true, true) => {}
            }
            if let Some(group) = table.get::<Option<String>>("CollisionGroup")? {
                filter.collision_group = if group.is_empty() {
                    "Default".to_owned()
                } else {
                    group
                };
            }
            if let Some(value) = table.get::<Option<bool>>("RespectCanCollide")? {
                filter.respect_can_collide = value;
            }
            if let Some(value) = table.get::<Option<bool>>("IgnoreWater")? {
                filter.ignore_water = value;
            }
            if let Some(value) = table.get::<Option<bool>>("BruteForceAllSlow")? {
                filter.bruteforce_all_slow = value;
            }
            if let Some(value) = table.get::<Option<f64>>("MaxResults")? {
                filter.max_results = value.max(0.0) as usize;
            }
            const KNOWN: &[&str] = &[
                "Exclude",
                "Include",
                "CollisionGroup",
                "RespectCanCollide",
                "IgnoreWater",
                "BruteForceAllSlow",
                "MaxResults",
            ];
            let mut unknown: Vec<String> = Vec::new();
            for pair in table.pairs::<Value, Value>() {
                let (key, _) = pair?;
                if let Value::String(key) = key
                    && let Ok(key) = key.to_str()
                    && !KNOWN.contains(&&*key)
                {
                    unknown.push(key.to_string());
                }
            }
            if !unknown.is_empty() {
                unknown.sort();
                return Err(mlua::Error::runtime(format!(
                    "query options has no field {}; it takes {}",
                    unknown.join(", "),
                    KNOWN.join(", "),
                )));
            }
            Ok(filter)
        }
        other => Err(mlua::Error::runtime(format!(
            "query options must be a RaycastParams, an OverlapParams, or a table, got {}",
            other.type_name()
        ))),
    }
}

impl crate::scripting::values::AstraIn for Option<crate::world_api::RaycastParams> {
    type AstraIn = Value;

    fn from_astra_in(value: Value, ctx: &Ctx) -> mlua::Result<Self> {
        if value.is_nil() {
            return Ok(None);
        }
        let filter = query_filter_arg(ctx, Some(value))?;
        let scene = ctx.world.borrow().scene_id();
        Ok(Some(crate::world_api::RaycastParams::from_filter(
            scene, &filter,
        )))
    }
}

impl crate::scripting::values::AstraOut for Option<crate::world_api::RaycastHit> {
    type Out = Value;

    fn to_astra_out(self, lua: &Lua, ctx: &Ctx) -> mlua::Result<Value> {
        match self {
            Some(hit) => LuaRaycastResult {
                ctx: ctx.clone(),
                hit: WorldRaycastHit {
                    instance: hit.instance.id(),
                    body: hit.body.map(|body| body.id()),
                    position: hit.position,
                    normal: hit.normal,
                    distance: hit.distance,
                    material: hit.material,
                },
            }
            .into_lua(lua),
            None => Ok(Value::Nil),
        }
    }
}
