use std::sync::Arc;

use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::audio::AudioStream;
use crate::scripting::context::Ctx;

pub(crate) fn samples_of(value: &Value, member: &str) -> mlua::Result<Vec<f32>> {
    match value {
        Value::Buffer(buffer) => {
            let bytes = buffer.to_vec();
            if bytes.len() % 4 != 0 {
                return Err(mlua::Error::runtime(format!(
                    "{member}: a buffer of samples holds 4-byte floats, and {} bytes is not a whole number of them",
                    bytes.len()
                )));
            }
            Ok(bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
                .collect())
        }
        Value::Table(table) => table.clone().sequence_values::<f32>().collect(),
        other => Err(mlua::Error::runtime(format!(
            "{member} takes samples as a buffer of f32s or a table of numbers, not a {}",
            other.type_name()
        ))),
    }
}

impl crate::scripting::values::AstraIn for Option<crate::world_api::PcmSamplesIn> {
    type AstraIn = Option<Value>;

    fn from_astra_in(value: Option<Value>, _: &Ctx) -> mlua::Result<Self> {
        match value.filter(|value| !value.is_nil()) {
            None => Ok(None),
            Some(value) => Ok(Some(crate::world_api::PcmSamplesIn(samples_of(
                &value, "SetPcm",
            )?))),
        }
    }
}

impl crate::scripting::values::AstraOut for Arc<AudioStream> {
    type Out = LuaAudioStream;

    fn to_astra_out(self, _: &mlua::Lua, _: &Ctx) -> mlua::Result<LuaAudioStream> {
        Ok(LuaAudioStream { stream: self })
    }
}

pub(crate) struct LuaAudioStream {
    pub(crate) stream: Arc<AudioStream>,
}

impl UserData for LuaAudioStream {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "AudioStream");
        fields.add_field_method_get("SampleRate", |_, this| Ok(this.stream.sample_rate));
        fields.add_field_method_get("Channels", |_, this| Ok(this.stream.channels));
        fields.add_field_method_get("QueuedSeconds", |_, this| Ok(this.stream.queued_seconds()));
        fields.add_field_method_get("PlayedSeconds", |_, this| Ok(this.stream.played_seconds()));
        fields.add_field_method_get("StarvedSeconds", |_, this| {
            Ok(this.stream.starved_seconds())
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Push", |_, this, samples: Value| {
            let samples = samples_of(&samples, "AudioStream:Push")?;
            Ok(this.stream.push(&samples))
        });
        methods.add_method("Clear", |_, this, ()| {
            this.stream.clear();
            Ok(())
        });
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("AudioStream"));
    }
}
