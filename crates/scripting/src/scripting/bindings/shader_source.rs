use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::InstanceId;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::instances::universal::{
    InstanceHandle, add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;

pub(crate) trait ShaderSourceHandle: InstanceHandle {
    const CLASS: &'static str;
    fn ctx(&self) -> &Ctx;
    fn id(&self) -> InstanceId;
}

macro_rules! shader_source_handle {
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

        impl ShaderSourceHandle for $name {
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

shader_source_handle!(LuaSurfaceShader, "SurfaceShader");
shader_source_handle!(LuaParticleOperator, "ParticleOperator");
shader_source_handle!(LuaGuiShader, "GuiShader");

fn add_shader_fields<T: ShaderSourceHandle + 'static, F: UserDataFields<T>>(fields: &mut F) {
    let fields = &mut PhaseGate::new(fields);
    add_universal_instance_fields(fields);
}

fn add_shader_methods<T: ShaderSourceHandle + UserData + 'static, M: UserDataMethods<T>>(
    methods: &mut M,
) {
    let methods = &mut PhaseGate::new(methods);
    add_universal_instance_methods(methods);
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
            Some(child) => instance_value(lua, this.ctx(), child),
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
            let id = |value: &mlua::AnyUserData| value.borrow::<T>().ok().map(|shader| shader.id());
            Ok(id(&this).is_some() && id(&this) == id(&other))
        },
    );
}

impl UserData for LuaSurfaceShader {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        add_shader_fields(fields);
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{SurfaceShaderMut, SurfaceShaderRef};
        let fields = &mut PhaseGate::new(fields);
        crate::world_api::surface_shader_source!(
            astra_view,
            fields,
            SurfaceShaderRef<'_>,
            SurfaceShaderMut<'_>
        );
        crate::world_api::surface_shader_compile!(
            astra_view,
            fields,
            SurfaceShaderRef<'_>,
            SurfaceShaderMut<'_>
        );
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        add_shader_methods(methods);
    }
}

impl UserData for LuaParticleOperator {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        add_shader_fields(fields);
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{ParticleOperatorMut, ParticleOperatorRef};
        let fields = &mut PhaseGate::new(fields);
        crate::world_api::particle_operator_source!(
            astra_view,
            fields,
            ParticleOperatorRef<'_>,
            ParticleOperatorMut<'_>
        );
        crate::world_api::particle_operator_compile!(
            astra_view,
            fields,
            ParticleOperatorRef<'_>,
            ParticleOperatorMut<'_>
        );
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        add_shader_methods(methods);
    }
}

impl UserData for LuaGuiShader {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        add_shader_fields(fields);
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{GuiShaderMut, GuiShaderRef};
        let fields = &mut PhaseGate::new(fields);
        crate::world_api::gui_shader_source!(
            astra_view,
            fields,
            GuiShaderRef<'_>,
            GuiShaderMut<'_>
        );
        crate::world_api::gui_shader_compile!(
            astra_view,
            fields,
            GuiShaderRef<'_>,
            GuiShaderMut<'_>
        );
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        add_shader_methods(methods);
    }
}
