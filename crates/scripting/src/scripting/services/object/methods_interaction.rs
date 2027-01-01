use mlua::{UserDataMethods, Value};

use crate::instance::ClassId;
use crate::scripting::instances::tree::tree_instance_reference;
use crate::scripting::services::json::service_instance_arg;
use crate::scripting::services::object::{LuaServiceObject, string_list_table};
use crate::scripting::signals::{LuaSignal, new_hub};
use crate::scripting::values::sequences::LuaTweenInfo;
use crate::world_api::TweensMut;

macro_rules! astra_tween_create {
    ($methods:ident, $read:ty, $write:ty; method "Create", $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method(
            "Create",
            |_, this, (target, info, properties): (Value, LuaTweenInfo, mlua::Table)| {
                let (target, prefix) = match crate::scripting::services::tween::builtin_target(&target) {
                    Some((id, kind, stamp)) => {
                        if this.ctx.world.borrow().instances().builtin_stamp(id, kind) != Some(stamp) {
                            return Err(mlua::Error::runtime(format!(
                                "Tweens:Create: this {} was removed from its instance",
                                kind.name()
                            )));
                        }
                        (id, Some((kind, stamp)))
                    }
                    None => (service_instance_arg(&this.ctx, target, "Tweens:Create")?, None),
                };
                let mut values = Vec::new();
                for pair in properties.pairs::<String, Value>() {
                    let (name, value) = pair?;
                    let name = match prefix {
                        Some((kind, _)) => format!("{}.{name}", kind.name()),
                        None => name,
                    };
                    values.push((name, value));
                }
                let (direct, astra) =
                    crate::scripting::services::tween::split_goals(&this.ctx, target, values);
                let call: fn(&mut TweensMut<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
                let id = {
                    let mut world = this.ctx.world.borrow_mut();
                    let handle = crate::world_api::Handle::new(world.scene_id(), target);
                    let id = call(
                        &mut TweensMut::unchecked(&mut world, this.id),
                        (handle, crate::scripting::services::tween::tween_info(&info), direct),
                    )
                    .map_err(|error| crate::scripting::view_members::method_refused("Create", error))?;
                    if let Some((kind, stamp)) = prefix {
                        world.bind_tween_component(id, kind, stamp);
                    }
                    id
                };
                Ok(crate::scripting::services::tween::lua_tween(&this.ctx, id, target, astra))
            },
        );
    };
    ($methods:ident, $read:ty, $write:ty; $($rest:tt)*) => {};
}

pub(super) fn add_service_methods_interaction<M: UserDataMethods<LuaServiceObject>>(
    methods: &mut M,
) {
    for (name, add) in [("AddTag", true), ("RemoveTag", false)] {
        methods.add_method(name, move |_, this, (instance, tag): (Value, String)| {
            this.only(ClassId::Tags, name)?;
            let id = tree_instance_reference(instance)?
                .ok_or_else(|| mlua::Error::runtime("expected Instance"))?;
            let mut world = this.ctx.world.borrow_mut();
            let result = if add {
                world.instances_mut().add_tag(id, &tag)
            } else {
                world.instances_mut().remove_tag(id, &tag)
            };
            result
                .map(|_| ())
                .map_err(|_| mlua::Error::runtime("expected a live Instance and nonempty tag"))
        });
    }
    methods.add_method("HasTag", |_, this, (instance, tag): (Value, String)| {
        this.only(ClassId::Tags, "HasTag")?;
        let id = tree_instance_reference(instance)?
            .ok_or_else(|| mlua::Error::runtime("expected Instance"))?;
        Ok(this.ctx.world.borrow().instances().has_tag(id, &tag))
    });
    methods.add_method("GetTags", |lua, this, instance: Value| {
        this.only(ClassId::Tags, "GetTags")?;
        let id = tree_instance_reference(instance)?
            .ok_or_else(|| mlua::Error::runtime("expected Instance"))?;
        string_list_table(lua, &this.ctx.world.borrow().instances().tags(id))
    });
    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::TagsRef;
        crate::world_api::tag_service_index!(astra_view_method, methods, TagsRef<'_>, TagsMut<'_>);
    }
    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::PromptsRef;
        crate::world_api::proximity_prompt_service_shown!(
            astra_view_method,
            methods,
            PromptsRef<'_>,
            PromptsMut<'_>
        );
    }
    methods.add_method("GetAddedSignal", |_, this, tag: String| {
        this.only(ClassId::Tags, "GetAddedSignal")?;
        let hub = this
            .ctx
            .collection_added
            .borrow_mut()
            .entry(tag)
            .or_insert_with(new_hub)
            .clone();
        Ok(LuaSignal { hub })
    });
    methods.add_method("GetRemovedSignal", |_, this, tag: String| {
        this.only(ClassId::Tags, "GetRemovedSignal")?;
        let hub = this
            .ctx
            .collection_removed
            .borrow_mut()
            .entry(tag)
            .or_insert_with(new_hub)
            .clone();
        Ok(LuaSignal { hub })
    });
    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::TweensRef;
        crate::world_api::tween_service_math!(
            astra_view_method,
            methods,
            TweensRef<'_>,
            TweensMut<'_>
        );
    }
    crate::world_api::tween_service_tweens!(astra_tween_create, methods, (), ());
}
