use mlua::{Function, UserDataMethods, Value};

use crate::instance::{ClassId, InstanceComponent};
use crate::scripting::instances::tree::{fire_zero_arg_instance_signal, tree_instance_reference};
use crate::scripting::services::object::{LuaServiceObject, instance_list_table};

pub(super) fn add_service_methods_gui<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    methods.add_method("Get", |lua, this, ()| {
        this.only(ClassId::Selection, "Get")?;
        let world = this.ctx.world.borrow();
        let id = this.id;
        let selected = world
            .node(id)
            .and_then(|node| match &node.component {
                InstanceComponent::SelectionService(selection) => Some(selection.selected.clone()),
                _ => None,
            })
            .unwrap_or_default();
        drop(world);
        instance_list_table(lua, &this.ctx, &selected)
    });
    methods.add_method("Set", |_, this, values: mlua::Table| {
        this.only(ClassId::Selection, "Set")?;
        let mut selected = Vec::new();
        for value in values.sequence_values::<Value>() {
            if let Some(id) = tree_instance_reference(value?)? {
                selected.push(id);
            }
        }
        let id = this.id;
        let mut world = this.ctx.world.borrow_mut();
        let Some(InstanceComponent::SelectionService(selection)) =
            world.node_mut(id).map(|node| &mut node.component)
        else {
            return Err(mlua::Error::runtime("Selection state is unavailable"));
        };
        selection.selected = selected;
        drop(world);
        fire_zero_arg_instance_signal(&this.ctx, id, "SelectionChanged");
        Ok(())
    });
    methods.add_method(
        "RegisterSetCore",
        |_, this, (name, callback): (String, Function)| {
            this.only(ClassId::UI, "RegisterSetCore")?;
            if !this.ctx.identity().is_interface() {
                return Err(mlua::Error::runtime(
                    "RegisterSetCore is only available to core scripts",
                ));
            }
            let identity = this.ctx.identity();
            this.ctx
                .core_setters
                .borrow_mut()
                .insert(name, (callback, identity));
            Ok(())
        },
    );
    methods.add_method("SetCore", |_, this, (name, value): (String, Value)| {
        this.only(ClassId::UI, "SetCore")?;
        let (callback, identity) = this
            .ctx
            .core_setters
            .borrow()
            .get(&name)
            .cloned()
            .ok_or_else(|| {
                mlua::Error::runtime(format!(
                    "SetCore: {name} has not been registered by the core scripts"
                ))
            })?;
        this.ctx
            .with_identity(Some(identity), || callback.call::<()>(value))
    });
    methods.add_method(
        "RegisterGetCore",
        |_, this, (name, callback): (String, Function)| {
            this.only(ClassId::UI, "RegisterGetCore")?;
            if !this.ctx.identity().is_interface() {
                return Err(mlua::Error::runtime(
                    "RegisterGetCore is only available to core scripts",
                ));
            }
            let identity = this.ctx.identity();
            this.ctx
                .core_getters
                .borrow_mut()
                .insert(name, (callback, identity));
            Ok(())
        },
    );
    methods.add_method("GetCore", |_, this, name: String| {
        this.only(ClassId::UI, "GetCore")?;
        let (callback, identity) = this
            .ctx
            .core_getters
            .borrow()
            .get(&name)
            .cloned()
            .ok_or_else(|| {
                mlua::Error::runtime(format!(
                    "GetCore: {name} has not been registered by the core scripts"
                ))
            })?;
        this.ctx
            .with_identity(Some(identity), || callback.call::<Value>(()))
    });
}
