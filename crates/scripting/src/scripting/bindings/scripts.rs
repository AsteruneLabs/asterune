use mlua::{UserDataFields, Value};

use crate::enums::RUNS_ON;
use crate::instance::{ClassId, InstanceComponent};
use crate::scripting::access::not_a_member;
use crate::scripting::instances::tree::{LuaTreeInstance, enum_item, enum_value};
use crate::scripting::values::identity::LuaEnumItem;
use crate::side::RUNS_ON_CLIENT;

const SOURCE_OWNERS: &str = "Source is only valid on Script, ModuleScript, \
     ComponentDefinition and System";

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    fields.add_field_method_get("Source", |lua, this| {
        let node = this.node()?;
        if let InstanceComponent::Script(script) = &node.component {
            if crate::scripting::compiled::is_compiled(&script.source) {
                return Ok(Value::String(lua.create_string("")?));
            }
            return Ok(Value::String(lua.create_string(&script.source)?));
        }
        Err(mlua::Error::runtime(SOURCE_OWNERS))
    });
    fields.add_field_method_set("Source", |_, this, value: Value| {
        let class = this.ctx.world.borrow().node(this.id).map(|node| node.class);
        if matches!(
            class,
            Some(
                ClassId::Script
                    | ClassId::ModuleScript
                    | ClassId::ComponentDefinition
                    | ClassId::System
            )
        ) {
            let Value::String(value) = value else {
                return Err(mlua::Error::runtime("Script.Source must be a string"));
            };
            let mut world = this.ctx.world.borrow_mut();
            let node = world
                .node_mut(this.id)
                .ok_or_else(|| mlua::Error::runtime("Instance is destroyed"))?;
            let InstanceComponent::Script(script) = &mut node.component else {
                return Err(mlua::Error::runtime(SOURCE_OWNERS));
            };
            script.source = value.to_str()?.to_owned();
            world.instances_mut().notify_changed(this.id, "Source");
            drop(world);
            this.ctx.note_script_changed(this.id);
            return Ok(());
        }
        Err(mlua::Error::runtime(SOURCE_OWNERS))
    });
    fields.add_field_method_get("Disabled", |_, this| {
        let node = this.node()?;
        if matches!(
            node.class,
            ClassId::ModuleScript | ClassId::ComponentDefinition
        ) {
            return Err(mlua::Error::runtime(format!(
                "Disabled is not valid on {}",
                node.class.name()
            )));
        }
        match &node.component {
            InstanceComponent::Script(script) => Ok(script.disabled),
            _ => Err(not_a_member("Disabled", node.class.name())),
        }
    });
    fields.add_field_method_set("Disabled", |_, this, value: bool| {
        let mut node = this.node_mut()?;
        if matches!(
            node.class,
            ClassId::ModuleScript | ClassId::ComponentDefinition
        ) {
            return Err(mlua::Error::runtime(format!(
                "Disabled is not valid on {}",
                node.class.name()
            )));
        }
        match &mut node.component {
            InstanceComponent::Script(script) => {
                script.disabled = value;
                drop(node);
                this.ctx.note_script_changed(this.id);
            }
            _ => {
                return Err(not_a_member("Disabled", node.class.name()));
            }
        };
        Ok(())
    });
    fields.add_field_method_get("RunsOn", |_, this| {
        let node = this.node()?;
        match (&node.component, node.class) {
            (InstanceComponent::Script(script), ClassId::Script) => {
                Ok(enum_item("RunsOn", RUNS_ON, u32::from(script.runs_on)))
            }
            _ => Err(not_a_member("RunsOn", node.class.name())),
        }
    });
    fields.add_field_method_set("RunsOn", |_, this, value: LuaEnumItem| {
        let runs_on = enum_value(value, "RunsOn", u32::from(RUNS_ON_CLIENT))?;
        let mut node = this.node_mut()?;
        let class = node.class;
        let InstanceComponent::Script(script) = &mut node.component else {
            return Err(not_a_member("RunsOn", class.name()));
        };
        if class != ClassId::Script {
            return Err(not_a_member("RunsOn", class.name()));
        }
        if script.runs_on == runs_on {
            return Ok(());
        }
        script.runs_on = runs_on;
        drop(node);
        this.ctx
            .world
            .borrow_mut()
            .instances_mut()
            .notify_changed(this.id, "RunsOn");
        this.ctx.note_script_changed(this.id);
        Ok(())
    });
    fields.add_field_method_get("StartsEarly", |_, this| {
        let node = this.node()?;
        match (&node.component, node.class) {
            (InstanceComponent::Script(script), ClassId::Script) => Ok(script.starts_early),
            _ => Err(not_a_member("StartsEarly", node.class.name())),
        }
    });
    fields.add_field_method_set("StartsEarly", |_, this, value: bool| {
        let mut node = this.node_mut()?;
        let class = node.class;
        let InstanceComponent::Script(script) = &mut node.component else {
            return Err(not_a_member("StartsEarly", class.name()));
        };
        if class != ClassId::Script {
            return Err(not_a_member("StartsEarly", class.name()));
        }
        if script.starts_early == value {
            return Ok(());
        }
        script.starts_early = value;
        drop(node);
        this.ctx
            .world
            .borrow_mut()
            .instances_mut()
            .notify_changed(this.id, "StartsEarly");
        this.ctx.note_script_changed(this.id);
        Ok(())
    });
}
