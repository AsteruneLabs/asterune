use mlua::{Lua, UserDataFields, Value};

use crate::enums::CONSTRAINT_ENUMS;
use crate::instance::{ClassId, ConstraintComponent, InstanceComponent, InstanceId};
use crate::scripting::access::not_a_member;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::{LuaTreeInstance, instance_value};
use crate::scripting::services::object::instance_part_id;
use crate::scripting::values::identity::LuaEnumItem;

pub(crate) fn install_constraint_enums(
    lua: &Lua,
    enum_root: &mlua::Table,
    enum_tables: &mlua::Table,
    next_index: &mut i32,
) -> mlua::Result<()> {
    for (enum_name, items) in CONSTRAINT_ENUMS {
        let table = lua.create_table()?;
        let mut listed = Vec::new();
        for (name, value) in *items {
            let item = LuaEnumItem {
                enum_type: enum_name,
                name,
                value: *value,
            };
            table.set(*name, item.clone())?;
            if !listed
                .iter()
                .any(|listed: &LuaEnumItem| listed.value == *value)
            {
                listed.push(item);
            }
        }
        let items_for_call = listed.clone();
        table.set(
            "GetEnumItems",
            lua.create_function(move |lua, ()| {
                let result = lua.create_table()?;
                for item in &items_for_call {
                    result.push(item.clone())?;
                }
                Ok(result)
            })?,
        )?;
        enum_root.set(*enum_name, table.clone())?;
        enum_tables.set(*next_index, table)?;
        *next_index += 1;
    }
    Ok(())
}

pub(crate) fn add_constraint_base_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    fields.add_field_method_get("Active", |_, this| {
        let world = this.ctx.world.borrow();
        let node = world
            .node(this.id)
            .ok_or_else(|| mlua::Error::runtime("Instance is destroyed"))?;
        match &node.component {
            InstanceComponent::PartLink(link) => {
                let active = link.enabled
                    && link.object0.is_some_and(|id| world.object(id).is_some())
                    && link.object1.is_some_and(|id| world.object(id).is_some())
                    && link.object0 != link.object1;
                Ok(active)
            }
            _ => Err(mlua::Error::runtime(
                "Active is only valid on Constraint, Weld and NoCollisionConstraint",
            )),
        }
    });
    fields.add_field_method_set("Active", |_, _, _: bool| {
        Err::<(), _>(mlua::Error::runtime(
            "Active is read-only; set Enabled and the attachments instead",
        ))
    });
}

pub(crate) fn add_part_link_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for name in ["Object0", "Object1"] {
        fields.add_field_method_get(name, move |lua, this| {
            let node = this.node()?;
            let id = match &node.component {
                InstanceComponent::PartLink(link) => {
                    if name == "Object0" {
                        link.object0
                    } else {
                        link.object1
                    }
                }
                InstanceComponent::Joint(joint) => {
                    if name == "Object0" {
                        joint.object0
                    } else {
                        joint.object1
                    }
                }
                _ => {
                    return Err(not_a_member(name, node.class.name()));
                }
            };
            drop(node);
            match id {
                Some(id) => instance_value(lua, &this.ctx, id),
                None => Ok(Value::Nil),
            }
        });
        fields.add_field_method_set(name, move |_, this, value: Value| {
            let part = match value {
                Value::Nil => None,
                other => Some(instance_part_id(&this.ctx, other, name)?),
            };
            let node = &mut *this.node_mut()?;
            match &mut node.component {
                InstanceComponent::PartLink(link) => {
                    if name == "Object0" {
                        link.object0 = part;
                    } else {
                        link.object1 = part;
                    }
                    link.captured = None;
                }
                InstanceComponent::Joint(joint) => {
                    if name == "Object0" {
                        joint.object0 = part;
                    } else {
                        joint.object1 = part;
                    }
                }
                _ => {
                    return Err(not_a_member(name, node.class.name()));
                }
            }
            Ok(())
        });
    }
}

pub(crate) fn constraint_class_matches(ctx: &Ctx, id: InstanceId, classes: &[ClassId]) -> bool {
    ctx.world.borrow().node(id).is_some_and(|node| {
        classes.contains(&node.class) && matches!(node.component, InstanceComponent::Constraint(_))
    })
}

pub(crate) fn shared_constraint(ctx: &Ctx, id: InstanceId) -> Option<ConstraintComponent> {
    match ctx.world.borrow().node(id)?.component {
        InstanceComponent::Constraint(component) => Some(component),
        _ => None,
    }
}

pub(crate) fn shared_constraint_edit(
    ctx: &Ctx,
    id: InstanceId,
    member: &str,
    edit: impl FnOnce(&mut ConstraintComponent) -> bool,
) -> mlua::Result<()> {
    let mut world = ctx.world.borrow_mut();
    let Some(node) = world.node_mut(id) else {
        return Err(mlua::Error::runtime("Instance is destroyed"));
    };
    let InstanceComponent::Constraint(component) = &mut node.component else {
        return Err(mlua::Error::runtime(format!(
            "{member} is not valid on this Instance"
        )));
    };
    if !edit(component) {
        return Err(mlua::Error::runtime(format!(
            "{member} is not valid on this Instance"
        )));
    }
    world.instances_mut().notify_changed(id, member.to_owned());
    Ok(())
}
