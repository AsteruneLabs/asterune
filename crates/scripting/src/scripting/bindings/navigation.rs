use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::InstanceId;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::instances::universal::{
    InstanceHandle, add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;

macro_rules! pathfinding_handle {
    ($name:ident, $class:literal) => {
        pub(crate) struct $name {
            pub(crate) ctx: Ctx,
            pub(crate) id: InstanceId,
        }

        impl InstanceHandle for $name {
            fn handle_ctx(&self) -> &Ctx {
                &self.ctx
            }
            fn handle_id(&self) -> mlua::Result<InstanceId> {
                Ok(self.id)
            }
        }

        impl Named for $name {
            const CLASS: &'static str = $class;
            fn ctx(&self) -> &Ctx {
                &self.ctx
            }
            fn id(&self) -> InstanceId {
                self.id
            }
        }
    };
}

pathfinding_handle!(LuaPathfindingLink, "PathfindingLink");

trait Named: Sized + 'static {
    const CLASS: &'static str;
    fn ctx(&self) -> &Ctx;
    fn id(&self) -> InstanceId;
}

fn add_meta<T: Named + InstanceHandle + UserData, M: UserDataMethods<T>>(methods: &mut M) {
    methods.add_meta_method(MetaMethod::Index, |lua, this, key: String| {
        if key == "WaitForChild" {
            return lua.named_registry_value::<Value>("asterune_wait_for_child");
        }
        let child = this
            .ctx()
            .world
            .borrow()
            .instances()
            .find_first_child(this.id(), &key, false);
        match child {
            Some(id) => instance_value(lua, this.ctx(), id),
            None => Err(mlua::Error::runtime(format!(
                "{key} is not a valid member of {}",
                T::CLASS
            ))),
        }
    });
    methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
        Ok(this
            .ctx()
            .world
            .borrow()
            .node(this.id())
            .map_or_else(|| T::CLASS.to_owned(), |node| node.name.clone()))
    });
    methods.add_meta_function(
        MetaMethod::Eq,
        |_, (this, other): (mlua::AnyUserData, Value)| {
            let Value::UserData(other) = other else {
                return Ok(false);
            };
            let id = |value: &mlua::AnyUserData| value.borrow::<T>().ok().map(|f| f.id());
            Ok(id(&this).is_some() && id(&this) == id(&other))
        },
    );
}

impl UserData for LuaPathfindingLink {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{PathfindingLinkMut, PathfindingLinkRef};
        let fields = &mut PhaseGate::new(fields);
        add_universal_instance_fields(fields);
        crate::world_api::pathfinding_link_ends!(
            astra_view,
            fields,
            PathfindingLinkRef<'_>,
            PathfindingLinkMut<'_>
        );
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        add_meta(methods);
    }
}
