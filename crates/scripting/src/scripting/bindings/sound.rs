use crate::scripting::values::{AstraArgs, AstraOut, AstraReturn};
use crate::world_api::{SoundMut, SoundRef, WorldError};
use mlua::{UserDataFields, UserDataMethods};

use crate::scripting::instances::tree::{LuaTreeInstance, instance_hub};
use crate::scripting::signals::LuaSignal;

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{
            ChorusSoundEffectMut, ChorusSoundEffectRef, CompressorSoundEffectMut,
            CompressorSoundEffectRef, DistortionSoundEffectMut, DistortionSoundEffectRef,
            EchoSoundEffectMut, EchoSoundEffectRef, EqualizerSoundEffectMut,
            EqualizerSoundEffectRef, FlangeSoundEffectMut, FlangeSoundEffectRef,
            PitchShiftSoundEffectMut, PitchShiftSoundEffectRef, SoundEffectMut, SoundEffectRef,
            TremoloSoundEffectMut, TremoloSoundEffectRef,
        };
        crate::scripting::instances::class_dispatch::for_class("SoundEffect", || {
            crate::world_api::sound_effect_base!(
                astra_view,
                fields,
                SoundEffectRef<'_>,
                SoundEffectMut<'_>
            );
        });
        crate::scripting::instances::class_dispatch::for_class("ChorusSoundEffect", || {
            crate::world_api::chorus_sound_effect_shape!(
                astra_view,
                fields,
                ChorusSoundEffectRef<'_>,
                ChorusSoundEffectMut<'_>
            );
        });
        crate::scripting::instances::class_dispatch::for_class("FlangeSoundEffect", || {
            crate::world_api::flange_sound_effect_shape!(
                astra_view,
                fields,
                FlangeSoundEffectRef<'_>,
                FlangeSoundEffectMut<'_>
            );
        });
        crate::scripting::instances::class_dispatch::for_class("EchoSoundEffect", || {
            crate::world_api::echo_sound_effect_shape!(
                astra_view,
                fields,
                EchoSoundEffectRef<'_>,
                EchoSoundEffectMut<'_>
            );
        });
        crate::scripting::instances::class_dispatch::for_class("EqualizerSoundEffect", || {
            crate::world_api::equalizer_sound_effect_bands!(
                astra_view,
                fields,
                EqualizerSoundEffectRef<'_>,
                EqualizerSoundEffectMut<'_>
            );
        });
        crate::scripting::instances::class_dispatch::for_class("PitchShiftSoundEffect", || {
            crate::world_api::pitch_shift_sound_effect_shape!(
                astra_view,
                fields,
                PitchShiftSoundEffectRef<'_>,
                PitchShiftSoundEffectMut<'_>
            );
        });
        crate::scripting::instances::class_dispatch::for_class("TremoloSoundEffect", || {
            crate::world_api::tremolo_sound_effect_shape!(
                astra_view,
                fields,
                TremoloSoundEffectRef<'_>,
                TremoloSoundEffectMut<'_>
            );
        });
        crate::scripting::instances::class_dispatch::for_class("DistortionSoundEffect", || {
            crate::world_api::distortion_sound_effect_shape!(
                astra_view,
                fields,
                DistortionSoundEffectRef<'_>,
                DistortionSoundEffectMut<'_>
            );
        });
        crate::scripting::instances::class_dispatch::for_class("CompressorSoundEffect", || {
            crate::world_api::compressor_sound_effect_shape!(
                astra_view,
                fields,
                CompressorSoundEffectRef<'_>,
                CompressorSoundEffectMut<'_>
            );
        });
    }
    crate::scripting::instances::class_dispatch::for_class("Sound", || {
        crate::world_api::sound_playback!(astra_sound_property, fields);
        crate::world_api::sound_spatial!(astra_sound_property, fields);
        crate::world_api::sound_state!(astra_sound_reading, fields);
        crate::world_api::sound_signals!(astra_sound_signal, fields);
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{SoundMut, SoundRouteRef};
        crate::world_api::sound_routing!(astra_view, fields, SoundRouteRef<'_>, SoundMut<'_>);
    });
    crate::scripting::instances::class_dispatch::for_class("SoundGroup", || {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{SoundGroupMut, SoundGroupRef};
        crate::world_api::sound_group_mix!(
            astra_view,
            fields,
            SoundGroupRef<'_>,
            SoundGroupMut<'_>
        );
    });
    crate::scripting::instances::class_dispatch::for_class("VideoFrame", || {
        crate::world_api::video_frame_signals!(astra_video_signal, fields);
    });
}

pub(crate) fn add_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    crate::scripting::instances::class_dispatch::for_class("Sound", || {
        crate::world_api::sound_control!(astra_sound_method, methods);
    });
    crate::scripting::instances::class_dispatch::for_class("VideoFrame", || {
        use crate::world_api::VideoFrameMut;
        crate::world_api::video_frame_control!(astra_video_method, methods);
    });
    crate::scripting::instances::class_dispatch::for_class("Sound", || {
        crate::world_api::sound_pcm!(astra_sound_method, methods);
    });
}

macro_rules! astra_sound_method {
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as AstraArgs>::Astra| {
            let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut SoundMut<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                call(&mut SoundMut::unchecked(&mut world, this.id), args)
                    .map_err(|error| sound_method_error($name, error))?
            };
            this.ctx.dispatch_sound_events(lua);
            AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}
use astra_sound_method;

macro_rules! astra_video_method {
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as AstraArgs>::Astra| {
            let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut crate::world_api::VideoFrameMut<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                call(&mut crate::world_api::VideoFrameMut::unchecked(&mut world, this.id), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            this.ctx.dispatch_video_events(lua);
            AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}
use astra_video_method;

macro_rules! astra_video_signal {
    ($fields:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            crate::world_api::VideoFrameRef::of(&this.ctx.world.borrow(), this.id)
                .map_err(|error| crate::scripting::view_members::refused($name, error))?;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, this.id, $name),
            })
        });
    };
}
use astra_video_signal;

fn sound_method_error(name: &str, error: WorldError) -> mlua::Error {
    match error {
        WorldError::Invalid { .. } => {
            mlua::Error::runtime(format!("{name} takes a finite audio time"))
        }
        _ => mlua::Error::runtime(format!("{name} is only valid on Sound")),
    }
}

macro_rules! astra_sound_reading {
    ($fields:ident; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let sound = SoundRef::of(&world, this.id)
                    .map_err(|_| crate::scripting::access::destroyed())?;
                $get(&sound)
            };
            AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
}
use astra_sound_reading;

macro_rules! astra_sound_signal {
    ($fields:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, this.id, $name),
            })
        });
    };
}
use astra_sound_signal;

macro_rules! astra_sound_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        sound_property(
            $fields,
            $name,
            |sound| $get(sound),
            |sound, value| $set(sound, value),
        );
    };
}
use astra_sound_property;

fn sound_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: crate::scripting::values::AstraValue + 'static,
    G: for<'a> Fn(&crate::world_api::SoundRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(
            &'a mut crate::world_api::SoundMut<'w>,
            V,
        ) -> Result<(), crate::world_api::WorldError>
        + Send
        + Sync
        + 'static,
{
    fields.add_field_method_get(name, move |_, this| {
        let world = this.ctx.world.borrow();
        let sound = crate::world_api::SoundRef::of(&world, this.id)
            .map_err(|_| crate::scripting::access::destroyed())?;
        Ok(get(&sound).to_astra())
    });
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut crate::world_api::SoundMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(|error| match error {
            crate::world_api::WorldError::Invalid { .. } => {
                mlua::Error::runtime("the value must be finite")
            }
            _ => crate::scripting::access::destroyed(),
        })
    });
}
