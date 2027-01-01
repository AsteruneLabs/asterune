use mlua::{UserDataFields, UserDataMethods};

use crate::scripting::instances::tree::LuaTreeInstance;

pub(crate) fn add_material_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    use crate::scripting::instances::class_dispatch::for_class;
    use crate::scripting::view_members::astra_view;
    use crate::world_api::{MaterialVariantMut, MaterialVariantRef};
    for_class("MaterialVariant", || {
        crate::world_api::material_variant_channels!(
            astra_view,
            fields,
            MaterialVariantRef<'_>,
            MaterialVariantMut<'_>
        );
        crate::world_api::material_variant_look!(
            astra_view,
            fields,
            MaterialVariantRef<'_>,
            MaterialVariantMut<'_>
        );
        crate::world_api::material_variant_shader!(
            astra_view,
            fields,
            MaterialVariantRef<'_>,
            MaterialVariantMut<'_>
        );
        crate::world_api::material_variant_shader_state!(
            astra_view,
            fields,
            MaterialVariantRef<'_>,
            MaterialVariantMut<'_>
        );
    });
}

pub(crate) fn add_material_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    use crate::scripting::view_members::astra_view_method;
    use crate::world_api::{MaterialVariantMut, MaterialVariantRef, ShaderParameter};
    crate::scripting::instances::class_dispatch::for_class("MaterialVariant", || {
        crate::world_api::material_variant_shader!(
            astra_view_method,
            methods,
            MaterialVariantRef<'_>,
            MaterialVariantMut<'_>
        );
        crate::world_api::material_variant_shader_state!(
            astra_view_method,
            methods,
            MaterialVariantRef<'_>,
            MaterialVariantMut<'_>
        );
    });
}
