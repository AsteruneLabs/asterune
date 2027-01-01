use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::scripting;
use crate::scripting::instances::changed_fields::ChangedFields;
use crate::scripting::instances::tree;
use crate::scripting::instances::tree::{instance_value, parent_id, tree_instance_reference};
use crate::scripting::instances::universal::{
    add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::objects::object::{LuaObject, object_is_a};
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::services::object::instance_list_table;
use crate::scripting::signals::{LuaSignal, new_hub};
use crate::scripting::values::{AstraArgs, AstraReturn, AstraValue};
use crate::world_api::{
    Contact, Drawing, Handle, Object, ObjectMut, ObjectRef, RigJointInfo, Transform, WorldError,
};
use glam::Vec3;

macro_rules! astra_object_member {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        astra_object_member!($fields; property_read $name, $get);
        object_setter(&mut *$fields.0, $name, |part, value| $set(part, value));
    };
    ($fields:ident; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |_, this| {
            let world = this.ctx.world.borrow();
            let drawing = || this.ctx.drawing.get();
            match ObjectRef::found(&world, this.id, Drawing::Ask(&drawing)) {
                Some(object) => Ok(AstraValue::to_astra(
                    crate::scripting::values::Readout::readout($get(&object)).map_err(scene_error)?,
                )),
                None => Err(mlua::Error::runtime("Object is destroyed")),
            }
        });
    };
    ($fields:ident; method $($rest:tt)*) => {};
    ($fields:ident; method_read $($rest:tt)*) => {};
    ($fields:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            this.ctx.note_scripted(this.id);
            let hubs = match $name {
                "Touched" => &this.ctx.touched,
                _ => &this.ctx.touch_ended,
            };
            let hub = hubs.borrow_mut().entry(this.id).or_insert_with(new_hub).clone();
            Ok(LuaSignal { hub })
        });
    };
}

macro_rules! astra_object_reading {
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as AstraArgs>::Astra| {
            let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut ObjectRef<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let Some(mut object) = ObjectRef::found(&world, this.id, Drawing::Known(false)) else {
                    return Err(mlua::Error::runtime("Object is destroyed"));
                };
                call(&mut object, args).map_err(scene_error)?
            };
            AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident; method $($rest:tt)*) => {};
    ($methods:ident; property $($rest:tt)*) => {};
    ($methods:ident; property_read $($rest:tt)*) => {};
    ($methods:ident; event $($rest:tt)*) => {};
}

macro_rules! astra_object_method {
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as AstraArgs>::Astra| {
            let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut ObjectMut<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                call(&mut ObjectMut::unchecked(&mut world, this.id), args)
                    .map_err(|error| object_member_error($name, error))?
            };
            AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        astra_object_method!($methods; method $name, $call, ($($arg,)*), $ret);
    };
    ($methods:ident; property $($rest:tt)*) => {};
    ($methods:ident; property_read $($rest:tt)*) => {};
}

fn object_setter<F, V, S>(fields: &mut F, name: &'static str, set: S)
where
    F: UserDataFields<LuaObject>,
    V: AstraValue + 'static,
    S: for<'a, 'w> Fn(&'a mut ObjectMut<'w>, V) -> Result<(), WorldError> + Send + Sync + 'static,
{
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut ObjectMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(scene_error)
    });
}

macro_rules! astra_object_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        astra_object_member!($fields; property $name, $get, $set);
    };
}

fn object_member_error(name: &str, error: WorldError) -> mlua::Error {
    match error {
        WorldError::WrongClass { found, .. } => {
            mlua::Error::runtime(format!("{name} is not a valid member of {found}"))
        }
        other => scene_error(other),
    }
}

fn scene_error(error: WorldError) -> mlua::Error {
    match error {
        WorldError::Gone { .. } => mlua::Error::runtime("Object is destroyed"),
        other => mlua::Error::runtime(other.to_string()),
    }
}

impl UserData for LuaObject {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        let fields = &mut ChangedFields(fields);
        add_universal_instance_fields(fields);
        fields.add_field_method_get("Name", |_, this| {
            let world = this.ctx.world.borrow();
            world
                .node(this.id)
                .map(|node| node.name.clone())
                .ok_or_else(|| mlua::Error::runtime("Object is destroyed"))
        });
        fields.add_field_method_set("Name", |_, this, value: String| {
            let mut world = this.ctx.world.borrow_mut();
            let instances = world.instances_mut();
            instances
                .set_name(this.id, value)
                .map_err(|_| mlua::Error::runtime("Object is destroyed"))?;
            Ok(())
        });
        fields.add_field_method_get("ClassName", |_, _| Ok("Object"));
        crate::world_api::object_frame!(astra_object_property, fields);
        fields.add_field_method_get("Parent", |lua, this| {
            let parent = this
                .ctx
                .world
                .borrow()
                .node(this.id)
                .and_then(|node| node.parent);
            match parent {
                Some(id) => instance_value(lua, &this.ctx, id),
                None => Ok(Value::Nil),
            }
        });
        fields.add_field_method_set("Parent", |_, this, value: Value| {
            let parent = parent_id(&this.ctx, &value)?;
            this.ctx
                .world
                .borrow_mut()
                .try_set_instance_parent(this.id, parent)
                .map_err(|refusal| {
                    mlua::Error::runtime(format!("cannot set Parent: {}", refusal.reason()))
                })
        });
        crate::world_api::object_contact!(astra_object_member, fields);
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        methods.add_method("Destroy", |_, this, options: Option<mlua::Table>| {
            let after = match &options {
                Some(options) => options.get::<Option<f64>>("After")?,
                None => None,
            };
            if let Some(after) = after.filter(|after| *after > 0.0) {
                if !after.is_finite() {
                    return Err(mlua::Error::runtime(
                        "Destroy's After is a number of seconds",
                    ));
                }
                let mut world = this.ctx.world.borrow_mut();
                if world.node(this.id).is_none() {
                    return Err(mlua::Error::runtime("Object is destroyed"));
                }
                world.destroy_after(this.id, after);
                return Ok(());
            }
            if this.ctx.world.borrow_mut().return_to_pool(this.id) {
                return Ok(());
            }
            this.ctx.touched.borrow_mut().remove(&this.id);
            this.ctx.touch_ended.borrow_mut().remove(&this.id);
            this.ctx
                .world
                .borrow_mut()
                .instances_mut()
                .destroy(this.id)
                .map_err(|_| mlua::Error::runtime("Object is destroyed"))
        });
        crate::world_api::object_group!(astra_object_method, methods);
        crate::world_api::object_solid!(astra_object_method, methods);
        crate::world_api::object_extent!(astra_object_reading, methods);
        crate::world_api::object_contact!(astra_object_reading, methods);
        crate::world_api::object_rig!(astra_object_reading, methods);
        crate::world_api::object_curve!(astra_object_reading, methods);
        crate::world_api::object_curve_edit!(astra_object_method, methods);
        crate::world_api::object_destructible!(astra_object_method, methods);
        methods.add_method("Clone", |lua, this, ()| {
            let id = {
                let mut world = this.ctx.world.borrow_mut();
                let arena = world.instances_mut();
                if !arena.get(this.id).is_some_and(|node| node.archivable) {
                    if arena.get(this.id).is_none() {
                        return Err(mlua::Error::runtime("Object is destroyed"));
                    }
                    return Ok(Value::Nil);
                }
                arena
                    .clone_subtree(this.id)
                    .map_err(|_| mlua::Error::runtime("Object cannot be cloned"))?
            };
            tree::instance_value(lua, &this.ctx, id)
        });
        methods.add_method("IsA", |_, _, wanted: String| Ok(object_is_a(&wanted)));
        methods.add_method("GetChildren", |lua, this, ()| {
            let ids = this.ctx.world.borrow().instances().children(this.id);
            instance_list_table(lua, &this.ctx, &ids)
        });
        methods.add_method("GetDescendants", |lua, this, ()| {
            let ids = this.ctx.world.borrow().instances().descendants(this.id);
            instance_list_table(lua, &this.ctx, &ids)
        });
        methods.add_method(
            "FindFirstChild",
            |lua, this, (name, recursive): (String, Option<bool>)| {
                let id = this.ctx.world.borrow().instances().find_first_child(
                    this.id,
                    &name,
                    recursive.unwrap_or(false),
                );
                match id {
                    Some(id) => instance_value(lua, &this.ctx, id),
                    None => Ok(Value::Nil),
                }
            },
        );
        methods.add_method("FindFirstChildOfClass", |lua, this, class: String| {
            let world = this.ctx.world.borrow();
            let id = world.data_model.reflection.class(&class).and_then(|class| {
                world
                    .instances()
                    .find_first_child_of_class(this.id, class.id, false)
            });
            drop(world);
            match id {
                Some(id) => instance_value(lua, &this.ctx, id),
                None => Ok(Value::Nil),
            }
        });
        methods.add_method(
            "FindFirstChildWhichIsA",
            |lua, this, (class, recursive): (String, Option<bool>)| {
                let id = this
                    .ctx
                    .world
                    .borrow()
                    .instances()
                    .find_first_child_which_is_a(this.id, &class, recursive.unwrap_or(false));
                match id {
                    Some(id) => instance_value(lua, &this.ctx, id),
                    None => Ok(Value::Nil),
                }
            },
        );
        methods.add_method("ClearAllChildren", |_, this, ()| {
            this.ctx
                .world
                .borrow_mut()
                .instances_mut()
                .clear_all_children(this.id)
                .map_err(|_| mlua::Error::runtime("Object is destroyed"))
        });
        methods.add_method("GetFullName", |_, this, ()| {
            Ok(this
                .ctx
                .world
                .borrow()
                .instances()
                .full_name(this.id)
                .unwrap_or_default())
        });
        methods.add_method("IsDescendantOf", |_, this, other: Value| {
            let Some(other) = tree_instance_reference(other)? else {
                return Ok(false);
            };
            Ok(this
                .ctx
                .world
                .borrow()
                .instances()
                .is_descendant_of(this.id, other))
        });
        methods.add_meta_method(MetaMethod::Index, |lua, this, key: String| {
            if key == "WaitForChild" {
                return lua.named_registry_value::<Value>("asterune_wait_for_child");
            }
            let child = this
                .ctx
                .world
                .borrow()
                .instances()
                .find_first_child(this.id, &key, false);
            match child {
                Some(id) => scripting::instance_value(lua, &this.ctx, id),
                None => Err(crate::scripting::access::not_a_member(&key, "Object")),
            }
        });
        methods.add_meta_method(
            MetaMethod::NewIndex,
            |_, _, (key, _): (String, Value)| -> mlua::Result<()> {
                Err(crate::scripting::access::not_a_member(&key, "Object"))
            },
        );
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            let world = this.ctx.world.borrow();
            Ok(world
                .node(this.id)
                .map(|node| node.name.clone())
                .unwrap_or_default())
        });
        methods.add_meta_function(
            MetaMethod::Eq,
            |_, (this, other): (mlua::AnyUserData, Value)| {
                fn id_of(value: &mlua::AnyUserData) -> Option<u64> {
                    value.borrow::<LuaObject>().ok().map(|object| object.id)
                }
                let Value::UserData(other) = other else {
                    return Ok(false);
                };
                Ok(match (id_of(&this), id_of(&other)) {
                    (Some(left), Some(right)) => left == right,
                    _ => false,
                })
            },
        );
    }
}
