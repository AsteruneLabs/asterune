use mlua::{UserDataFields, UserDataMethods};

use crate::scripting::instances::tree::LuaTreeInstance;

pub(crate) fn add_vfx_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    use crate::scripting::view_members::astra_view_method;
    use crate::world_api::{EmitterMut, EmitterRef, ShaderParameter};
    crate::scripting::instances::class_dispatch::for_class("ParticleEmitter", || {
        crate::world_api::particle_emitter_bursts!(
            astra_view_method,
            methods,
            EmitterRef<'_>,
            EmitterMut<'_>
        );
        crate::world_api::particle_emitter_operator!(
            astra_view_method,
            methods,
            EmitterRef<'_>,
            EmitterMut<'_>
        );
        crate::world_api::particle_emitter_operator_state!(
            astra_view_method,
            methods,
            EmitterRef<'_>,
            EmitterMut<'_>
        );
    });
}

pub(crate) fn add_ribbon_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    use crate::scripting::instances::class_dispatch::for_class;
    use crate::scripting::view_members::astra_view;
    use crate::world_api::{BeamMut, BeamRef, TrailMut, TrailRef};
    for_class("Beam", || {
        crate::world_api::beam_ribbon!(astra_view, fields, BeamRef<'_>, BeamMut<'_>);
        crate::world_api::beam_shape!(astra_view, fields, BeamRef<'_>, BeamMut<'_>);
    });
    for_class("Trail", || {
        crate::world_api::trail_ribbon!(astra_view, fields, TrailRef<'_>, TrailMut<'_>);
        crate::world_api::trail_shape!(astra_view, fields, TrailRef<'_>, TrailMut<'_>);
    });
}

pub(crate) fn add_particle_emitter_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    use crate::scripting::view_members::astra_view;
    use crate::world_api::{EmitterMut, EmitterRef};
    crate::scripting::instances::class_dispatch::for_class("ParticleEmitter", || {
        crate::world_api::particle_emitter_emission!(
            astra_view,
            fields,
            EmitterRef<'_>,
            EmitterMut<'_>
        );
        crate::world_api::particle_emitter_appearance!(
            astra_view,
            fields,
            EmitterRef<'_>,
            EmitterMut<'_>
        );
        crate::world_api::particle_emitter_collision!(
            astra_view,
            fields,
            EmitterRef<'_>,
            EmitterMut<'_>
        );
        crate::world_api::particle_emitter_operator!(
            astra_view,
            fields,
            EmitterRef<'_>,
            EmitterMut<'_>
        );
        crate::world_api::particle_emitter_operator_state!(
            astra_view,
            fields,
            EmitterRef<'_>,
            EmitterMut<'_>
        );
    });
}
