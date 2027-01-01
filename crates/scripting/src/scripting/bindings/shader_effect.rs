use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::InstanceId;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::instances::universal::{
    InstanceHandle, add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::spatial::LuaVec3;
use crate::scripting::view_members::{astra_view, astra_view_method};
use crate::world_api::{ShaderEffectMut, ShaderEffectRef};

pub(crate) struct LuaShaderEffect {
    pub(crate) ctx: Ctx,
    pub(crate) id: InstanceId,
}

impl InstanceHandle for LuaShaderEffect {
    fn handle_ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn handle_id(&self) -> mlua::Result<InstanceId> {
        Ok(self.id)
    }
}

pub(crate) fn parameter_of(value: &Value) -> mlua::Result<[f32; 4]> {
    let value = match value {
        Value::Integer(number) => [*number as f32, 0.0, 0.0, 0.0],
        Value::Number(number) => [*number as f32, 0.0, 0.0, 0.0],
        Value::Boolean(flag) => [f32::from(u8::from(*flag)), 0.0, 0.0, 0.0],
        Value::Vector(vector) => [vector.x(), vector.y(), vector.z(), 0.0],
        Value::Table(table) => {
            let mut out = [0.0; 4];
            for (index, number) in table.clone().sequence_values::<f32>().take(4).enumerate() {
                out[index] = number?;
            }
            out
        }
        Value::UserData(data) => {
            if let Ok(vector) = data.borrow::<LuaVec3>() {
                [vector.0.x, vector.0.y, vector.0.z, 0.0]
            } else if let Ok(vector) = data.borrow::<LuaVec2>() {
                [vector.0.x, vector.0.y, 0.0, 0.0]
            } else if let Ok(color) = data.borrow::<LuaColor>() {
                [color.0[0], color.0[1], color.0[2], 1.0]
            } else {
                return Err(mlua::Error::runtime(
                    "a parameter is a number, Vector2, Vector3, Color or up to four numbers",
                ));
            }
        }
        _ => {
            return Err(mlua::Error::runtime(
                "a parameter is a number, Vector2, Vector3, Color or up to four numbers",
            ));
        }
    };
    if value.iter().any(|component| !component.is_finite()) {
        return Err(mlua::Error::runtime("parameters must be finite"));
    }
    Ok(value)
}

impl UserData for LuaShaderEffect {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        add_universal_instance_fields(fields);
        crate::world_api::shader_effect_pass!(
            astra_view,
            fields,
            ShaderEffectRef<'_>,
            ShaderEffectMut<'_>
        );
        crate::world_api::shader_effect_state!(
            astra_view,
            fields,
            ShaderEffectRef<'_>,
            ShaderEffectMut<'_>
        );
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        crate::world_api::shader_effect_pass!(
            astra_view_method,
            methods,
            ShaderEffectRef<'_>,
            ShaderEffectMut<'_>
        );
        crate::world_api::shader_effect_state!(
            astra_view_method,
            methods,
            ShaderEffectRef<'_>,
            ShaderEffectMut<'_>
        );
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
                Some(id) => instance_value(lua, &this.ctx, id),
                None => Err(mlua::Error::runtime(format!(
                    "{key} is not a valid member of ShaderEffect"
                ))),
            }
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(this
                .ctx
                .world
                .borrow()
                .node(this.id)
                .map_or_else(|| "ShaderEffect".to_owned(), |node| node.name.clone()))
        });
        methods.add_meta_function(
            MetaMethod::Eq,
            |_, (this, other): (mlua::AnyUserData, Value)| {
                let Value::UserData(other) = other else {
                    return Ok(false);
                };
                let id = |value: &mlua::AnyUserData| {
                    value
                        .borrow::<LuaShaderEffect>()
                        .ok()
                        .map(|effect| effect.id)
                };
                Ok(id(&this).is_some() && id(&this) == id(&other))
            },
        );
    }
}
