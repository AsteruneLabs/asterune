use crate::instance::ClassId;
use crate::reflection::registry::descriptors::MemberDescriptor;

pub(super) fn add_members_sound(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    if id == Audio {
        let mix = crate::world_api::sound_service_mix_reflection(id);
        let listener = crate::world_api::sound_service_listener_reflection(id);
        let listening = crate::world_api::sound_service_listening_reflection(id);
        let declared = |name: &str| {
            mix.iter()
                .chain(&listener)
                .chain(&listening)
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        members.extend(["RespectFilteringEnabled", "MasterVolume", "Listener"].map(declared));
        members.extend([declared("GetAudioTime")]);
    }
    if id == Sound {
        members.extend(crate::world_api::sound_playback_reflection(id));
        let families: Vec<_> = [
            crate::world_api::sound_spatial_reflection(id),
            crate::world_api::sound_state_reflection(id),
            crate::world_api::sound_control_reflection(id),
            crate::world_api::sound_signals_reflection(id),
            crate::world_api::sound_routing_reflection(id),
            crate::world_api::sound_pcm_reflection(id),
        ]
        .concat();
        let declared = |name: &str| {
            families
                .iter()
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        members.extend([
            declared("Playing"),
            declared("PlaybackPosition"),
            declared("Duration"),
            declared("RolloffMinDistance"),
            declared("RolloffMaxDistance"),
            declared("RollOffMode"),
            declared("SoundGroup"),
            declared("Play"),
            declared("Pause"),
            declared("Stop"),
            declared("Resume"),
            declared("PlayAt"),
            declared("SetPcm"),
            declared("CreateStream"),
            declared("Played"),
            declared("Paused"),
            declared("Stopped"),
            declared("Ended"),
            declared("DidLoop"),
        ]);
    }
    if id == SoundGroup {
        members.extend(crate::world_api::sound_group_mix_reflection(id));
    }
    if id.is_a("SoundEffect") {
        members.extend(crate::world_api::sound_effect_base_reflection(id));
    }
    if id == ChorusSoundEffect {
        members.extend(crate::world_api::chorus_sound_effect_shape_reflection(id));
    }
    if id == FlangeSoundEffect {
        members.extend(crate::world_api::flange_sound_effect_shape_reflection(id));
    }
    if id == EchoSoundEffect {
        members.extend(crate::world_api::echo_sound_effect_shape_reflection(id));
    }
    if id == EqualizerSoundEffect {
        members.extend(crate::world_api::equalizer_sound_effect_bands_reflection(
            id,
        ));
    }
    if id == PitchShiftSoundEffect {
        members.extend(crate::world_api::pitch_shift_sound_effect_shape_reflection(
            id,
        ));
    }
    if id == TremoloSoundEffect {
        members.extend(crate::world_api::tremolo_sound_effect_shape_reflection(id));
    }
    if id == DistortionSoundEffect {
        members.extend(crate::world_api::distortion_sound_effect_shape_reflection(
            id,
        ));
    }
    if id == CompressorSoundEffect {
        members.extend(crate::world_api::compressor_sound_effect_shape_reflection(
            id,
        ));
    }
}
