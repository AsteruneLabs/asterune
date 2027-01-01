use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods};

use crate::scripting::context::Ctx;
use crate::scripting::instances::universal::{
    add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::view_members::{astra_service, astra_service_method};
use crate::world_api::{AudioMut, AudioRef};

pub(crate) struct LuaAudio {
    pub(crate) ctx: Ctx,
}

impl UserData for LuaAudio {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        add_universal_instance_fields(fields);
        fields.add_field_method_get("Name", |_, _| Ok("Audio"));
        fields.add_field_method_get("ClassName", |_, _| Ok("Audio"));
        crate::world_api::sound_service_mix!(astra_service, fields, AudioRef<'_>, AudioMut<'_>);
        crate::world_api::sound_service_listener!(
            astra_service,
            fields,
            AudioRef<'_>,
            AudioMut<'_>
        );
        crate::world_api::sound_service_listening!(
            astra_service,
            fields,
            AudioRef<'_>,
            AudioMut<'_>
        );
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        crate::world_api::sound_service_listener!(
            astra_service_method,
            methods,
            AudioRef<'_>,
            AudioMut<'_>
        );
        crate::world_api::sound_service_listening!(
            astra_service_method,
            methods,
            AudioRef<'_>,
            AudioMut<'_>
        );
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("Audio"));
    }
}
