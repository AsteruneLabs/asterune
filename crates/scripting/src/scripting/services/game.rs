use mlua::{Function, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::ClassId;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::instances::universal::{
    add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::signals::VmFunction;
use crate::shared_state::Shared;

fn service_capability_error(ctx: &Ctx, name: &str) -> Option<mlua::Error> {
    let class = ClassId::from_name(name)?;
    if let Some(module) = crate::datamodel::missing_module(class) {
        return Some(mlua::Error::runtime(format!(
            "'{name}' needs the {module} module, which this build leaves out"
        )));
    }
    let spec = crate::api::class_by_id(class);
    let capability = spec.capability;
    let identity = ctx.identity();
    if identity.holds(capability) {
        return None;
    }
    Some(mlua::Error::runtime(format!(
        "'{name}' needs the {} capability, which {} code does not hold",
        capability.name(),
        identity.execution().name(),
    )))
}

fn service_permission_error(lua: &Lua, ctx: &Ctx, name: &str) -> Option<mlua::Error> {
    let permission = match name {
        "Http" => "http",
        "Storage" => "storage",
        _ => return None,
    };
    crate::scripting::packages::package_permission_error(lua, ctx, permission)
}

pub(crate) struct LuaGame {
    pub(crate) ctx: Ctx,
    pub(crate) name: String,
    pub(crate) services: Shared<rustc_hash::FxHashMap<String, Value>>,
}

macro_rules! astra_game_member {
    ($fields:ident; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                $get(&crate::world_api::DataModelRef::of(&world))
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
}

impl UserData for LuaGame {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        add_universal_instance_fields(fields);
        fields.add_field_method_get("Name", |_, this| Ok(this.name.clone()));
        fields.add_field_method_get("ClassName", |_, this| {
            let _ = this;
            Ok("DataModel")
        });
        fields.add_field_method_get("OnClose", |_, this| {
            Ok(this
                .ctx
                .close_callbacks
                .borrow()
                .last()
                .map(|callback| callback.function.clone()))
        });
        fields.add_field_method_set("OnClose", |lua, this, callback: Option<Function>| {
            let mut callbacks = this.ctx.close_callbacks.borrow_mut();
            match callback {
                Some(callback) => callbacks.push(VmFunction::from_caller(lua, callback)),
                None => callbacks.clear(),
            }
            Ok(())
        });
        use crate::world_api::DataModelRef;
        crate::world_api::data_model_identity!(astra_game_member, fields);
        fields.add_field_method_get("World", |_, this| {
            Ok(this
                .services
                .borrow()
                .get("World")
                .cloned()
                .unwrap_or(Value::Nil))
        });
        fields.add_field_method_get("Players", |_, this| {
            Ok(this
                .services
                .borrow()
                .get("Players")
                .cloned()
                .unwrap_or(Value::Nil))
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        let get_service = |lua: &Lua, this: &Self, name: String| {
            if let Some(error) = service_capability_error(&this.ctx, &name) {
                return Err(error);
            }
            if let Some(error) = service_permission_error(lua, &this.ctx, &name) {
                return Err(error);
            }
            this.services.borrow().get(&name).cloned().ok_or_else(|| {
                mlua::Error::runtime(format!("'{name}' is not a valid Service name"))
            })
        };
        methods.add_method("GetService", get_service);
        methods.add_method("FindService", |lua, this, name: String| {
            if service_capability_error(&this.ctx, &name).is_some()
                || service_permission_error(lua, &this.ctx, &name).is_some()
            {
                return Ok(Value::Nil);
            }
            Ok(this
                .services
                .borrow()
                .get(&name)
                .cloned()
                .unwrap_or(Value::Nil))
        });
        methods.add_method("IsA", |_, this, wanted: String| {
            let _ = this;
            Ok(matches!(
                wanted.as_str(),
                "Instance" | "DataModel" | "ServiceProvider"
            ))
        });
        methods.add_method("BindToClose", |lua, this, callback: Function| {
            this.ctx
                .close_callbacks
                .borrow_mut()
                .push(VmFunction::from_caller(lua, callback));
            Ok(())
        });
        methods.add_meta_method(MetaMethod::Index, |lua, this, name: String| {
            if let Some(service) = this.services.borrow().get(&name).cloned() {
                return Ok(service);
            }
            if name == "WaitForChild" {
                return lua.named_registry_value::<Value>("asterune_wait_for_child");
            }
            let root = this.ctx.world.borrow().data_model.root;
            let child = this
                .ctx
                .world
                .borrow()
                .instances()
                .find_first_child(root, &name, false);
            match child {
                Some(child) => instance_value(lua, &this.ctx, child),
                None => Ok(Value::Nil),
            }
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(this.name.clone()));
    }
}
