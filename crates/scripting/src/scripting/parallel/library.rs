use mlua::{Function, Lua, UserDataFields, UserDataMethods, Value, Variadic};

use crate::enums::EXECUTION_MODES;
use crate::instance::{ClassId, ExecutionGroupComponent, InstanceComponent, InstanceId};
use crate::phase;
use crate::scripting::access::not_a_member;
use crate::scripting::context::{Ctx, KeyedSignal};
use crate::scripting::instances::tree::{LuaTreeInstance, enum_item, enum_value, instance_value};
use crate::scripting::instances::universal::keyed_instance_hub;
use crate::scripting::parallel::groups::{
    PostedMessage, group_is_parallel, install_group_mode_query, install_group_tags,
    install_state_id, require_parallel_group, tag_group,
};
use crate::scripting::parallel::shared_lua::{install_shared_table, to_shared};
use crate::scripting::script_identity::{current_identity, tag_identity};
use crate::scripting::signals::{LuaConnection, VmFunction};
use crate::scripting::values::identity::LuaEnumItem;

fn desynchronize_check(lua: &Lua) -> mlua::Result<bool> {
    if phase::in_parallel() {
        return Ok(false);
    }
    require_parallel_group(lua, "task.desynchronize()")?;
    Ok(true)
}

fn synchronize_check() -> bool {
    phase::in_parallel()
}

pub(crate) fn install_parallel_runtime(
    lua: &Lua,
    globals: &mlua::Table,
    ctx: &Ctx,
) -> mlua::Result<()> {
    install_state_id(lua)?;
    install_group_tags(lua)?;
    install_group_mode_query(lua, ctx)?;
    install_shared_table(lua, globals, ctx)?;

    let desync_check = lua.create_function(|lua, ()| desynchronize_check(lua))?;
    let sync_check = lua.create_function(|_, ()| Ok(synchronize_check()))?;

    let (desynchronize, synchronize): (Function, Function) = lua
        .load(
            r#"
            local desyncCheck, syncCheck = ...
            local function desynchronize()
                if desyncCheck() then
                    coroutine.yield("__asterune_desynchronize")
                end
            end
            local function synchronize()
                if syncCheck() then
                    coroutine.yield("__asterune_synchronize")
                end
            end
            return desynchronize, synchronize
            "#,
        )
        .set_name("=host")
        .call((desync_check, sync_check))?;

    let task: mlua::Table = globals.get("task")?;
    task.set("desynchronize", desynchronize)?;
    task.set("synchronize", synchronize)?;
    Ok(())
}

fn execution_group_guard(ctx: &Ctx, id: InstanceId, member: &str) -> mlua::Result<()> {
    let class = ctx.world.borrow().node(id).map(|node| node.class);
    if class == Some(ClassId::ExecutionGroup) {
        Ok(())
    } else {
        Err(mlua::Error::runtime(format!(
            "{member} is only valid on ExecutionGroup"
        )))
    }
}

fn message_topic(topic: &str, member: &str) -> mlua::Result<String> {
    if topic.is_empty() {
        return Err(mlua::Error::runtime(format!(
            "{member} expects a non-empty topic name"
        )));
    }
    Ok(topic.to_owned())
}

pub(crate) fn add_execution_group_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    fields.add_field_method_get("ExecutionMode", |_, this| {
        let group = this.component::<ExecutionGroupComponent>("ExecutionMode")?;
        Ok(enum_item(
            "ExecutionMode",
            EXECUTION_MODES,
            u32::from(group.mode),
        ))
    });
    fields.add_field_method_set("ExecutionMode", |_, this, value: LuaEnumItem| {
        let mode = enum_value(value, "ExecutionMode", 1)?;
        let mut node = this.node_mut()?;
        let InstanceComponent::ExecutionGroup(group) = &mut node.component else {
            return Err(not_a_member("ExecutionMode", node.class.name()));
        };
        if group.mode == mode {
            return Ok(());
        }
        group.mode = mode;
        drop(node);
        this.ctx.invalidate_group_state(this.id);
        Ok(())
    });
}

pub(crate) fn add_execution_group_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    methods.add_method(
        "Message",
        |_, this, (topic, arguments): (String, Variadic<Value>)| {
            execution_group_guard(&this.ctx, this.id, "ExecutionGroup:Message")?;
            let topic = message_topic(&topic, "ExecutionGroup:Message")?;
            let mut shared = Vec::with_capacity(arguments.len());
            for argument in arguments.iter() {
                shared.push(to_shared(argument, 0)?);
            }
            this.ctx.parallel.posted.borrow_mut().push(PostedMessage {
                group: this.id,
                topic,
                arguments: shared,
            });
            Ok(())
        },
    );

    methods.add_method(
        "OnMessage",
        |lua, this, (topic, handler): (String, Function)| {
            execution_group_guard(&this.ctx, this.id, "ExecutionGroup:OnMessage")?;
            let topic = message_topic(&topic, "ExecutionGroup:OnMessage")?;
            tag_identity(lua, handler.clone(), current_identity(lua));
            tag_group(lua, handler.clone(), Some(this.id));
            let hub = keyed_instance_hub(&this.ctx, this.id, KeyedSignal::Message, topic);
            let id = {
                let mut inner = hub.borrow_mut();
                let id = inner.next_id;
                inner.next_id += 1;
                inner.listeners.push((id, VmFunction::new(lua, handler)));
                id
            };
            Ok(LuaConnection { hub, id })
        },
    );

    methods.add_method(
        "OnMessageParallel",
        |lua, this, (topic, handler): (String, Function)| {
            execution_group_guard(&this.ctx, this.id, "ExecutionGroup:OnMessageParallel")?;
            let topic = message_topic(&topic, "ExecutionGroup:OnMessageParallel")?;
            let (parallel, name) = group_is_parallel(lua, this.id);
            if !parallel {
                return Err(mlua::Error::runtime(format!(
                    "ExecutionGroup:OnMessageParallel is not allowed on '{name}': its \
                     ExecutionMode is Serial. Bind with OnMessage, or set ExecutionMode to \
                     Parallel."
                )));
            }
            tag_identity(lua, handler.clone(), current_identity(lua));
            tag_group(lua, handler.clone(), Some(this.id));
            let hub = keyed_instance_hub(&this.ctx, this.id, KeyedSignal::Message, topic);
            let id = {
                let mut inner = hub.borrow_mut();
                let id = inner.next_id;
                inner.next_id += 1;
                inner.parallel.push((id, VmFunction::new(lua, handler)));
                id
            };
            Ok(LuaConnection { hub, id })
        },
    );

    methods.add_method("GetScripts", |lua, this, ()| {
        execution_group_guard(&this.ctx, this.id, "ExecutionGroup:GetScripts")?;
        let scripts: Vec<InstanceId> = {
            let world = this.ctx.world.borrow();
            world
                .instances()
                .descendants(this.id)
                .into_iter()
                .filter(|id| {
                    world.node(*id).is_some_and(|node| {
                        matches!(node.class, ClassId::Script | ClassId::ModuleScript)
                    })
                })
                .collect()
        };
        let list = lua.create_table()?;
        for (index, id) in scripts.into_iter().enumerate() {
            list.set(index + 1, instance_value(lua, &this.ctx, id)?)?;
        }
        Ok(list)
    });
}
