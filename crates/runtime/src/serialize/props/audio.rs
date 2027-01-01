use super::value::{get_bool, get_content, get_f32, get_i32, get_ref, get_u32};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        Audio => Component::Audio {
            doppler_scale: get_f32(p, "DopplerScale").unwrap_or(1.0),
            distance_factor: get_f32(p, "DistanceFactor").unwrap_or(1.0),
            rolloff_scale: get_f32(p, "RolloffScale").unwrap_or(1.0),
            ambient_reverb: get_u32(p, "AmbientReverb").unwrap_or(0) as u8,
            respect_filtering_enabled: get_bool(p, "RespectFilteringEnabled").unwrap_or(true),
            master_volume: get_f32(p, "MasterVolume").unwrap_or(1.0),
            listener: get_ref(p, "Listener"),
        },
        Sound => Component::Sound(crate::instance::SoundComponent {
            play_on_remove: get_bool(p, "PlayOnRemove").unwrap_or(false),
            transient: false,
            sound_id: get_content(p, "Asset").unwrap_or_default(),
            volume: get_f32(p, "Volume").unwrap_or(0.5).clamp(0.0, 10.0),
            pitch: get_f32(p, "PlaybackSpeed").unwrap_or(1.0).max(0.0),
            looped: get_bool(p, "Looped").unwrap_or(false),
            is_playing: get_bool(p, "Playing").unwrap_or(false),
            time_position: get_f32(p, "PlaybackPosition").unwrap_or(0.0).max(0.0),
            sound_length: get_f32(p, "Duration").unwrap_or(0.0).max(0.0),
            play_count: 0,
            min_distance: get_f32(p, "RolloffMinDistance").unwrap_or(3.0).max(0.0),
            max_distance: get_f32(p, "RolloffMaxDistance").unwrap_or(28.0).max(0.0),
            rolloff_mode: get_u32(p, "RollOffMode").unwrap_or(0).min(2) as u8,
            sound_group: get_ref(p, "SoundGroup"),
            playback_generation: 0,
            pause_generation: 0,
            stop_generation: 0,
            pcm: None,
            stream: None,
            play_at: None,
            loops: 0,
            asset_cache: Default::default(),
        }),
        SoundGroup => {
            let fresh = crate::instance::SoundGroupComponent::default();
            Component::SoundGroup(crate::instance::SoundGroupComponent {
                volume: get_f32(p, "Volume").unwrap_or(1.0).clamp(0.0, 10.0),
                send_to: get_ref(p, "SendTo"),
                send_level: get_f32(p, "SendLevel")
                    .unwrap_or(fresh.send_level)
                    .clamp(0.0, 1.0),
                ducked_by: get_ref(p, "DuckedBy"),
                duck_amount: get_f32(p, "DuckAmount")
                    .unwrap_or(fresh.duck_amount)
                    .clamp(0.0, 1.0),
                duck_attack: get_f32(p, "DuckAttack")
                    .unwrap_or(fresh.duck_attack)
                    .clamp(0.001, 10.0),
                duck_release: get_f32(p, "DuckRelease")
                    .unwrap_or(fresh.duck_release)
                    .clamp(0.001, 10.0),
            })
        }
        ChorusSoundEffect
        | EchoSoundEffect
        | EqualizerSoundEffect
        | FlangeSoundEffect
        | PitchShiftSoundEffect
        | TremoloSoundEffect
        | DistortionSoundEffect
        | CompressorSoundEffect => {
            let mut effect =
                crate::instance::SoundEffectComponent::for_class(class).unwrap_or_default();
            effect.enabled = get_bool(p, "Enabled").unwrap_or(effect.enabled);
            effect.priority = get_i32(p, "Priority").unwrap_or(effect.priority);
            effect.depth = get_f32(p, "Depth").unwrap_or(effect.depth);
            effect.rate = get_f32(p, "Rate").unwrap_or(effect.rate);
            effect.mix = get_f32(p, "Mix").unwrap_or(effect.mix);
            effect.delay = get_f32(p, "Delay").unwrap_or(effect.delay);
            effect.decay = get_f32(p, "Decay").unwrap_or(effect.decay);
            effect.dry_level = get_f32(p, "DryLevel").unwrap_or(effect.dry_level);
            effect.wet_level = get_f32(p, "WetLevel").unwrap_or(effect.wet_level);
            effect.feedback = get_f32(p, "Feedback").unwrap_or(effect.feedback);
            effect.low_gain = get_f32(p, "LowGain").unwrap_or(effect.low_gain);
            effect.mid_gain = get_f32(p, "MidGain").unwrap_or(effect.mid_gain);
            effect.high_gain = get_f32(p, "HighGain").unwrap_or(effect.high_gain);
            effect.low_frequency = get_f32(p, "LowFrequency").unwrap_or(effect.low_frequency);
            effect.mid_frequency = get_f32(p, "MidFrequency").unwrap_or(effect.mid_frequency);
            effect.high_frequency = get_f32(p, "HighFrequency").unwrap_or(effect.high_frequency);
            effect.octave = get_f32(p, "Octave").unwrap_or(effect.octave);
            effect.duty = get_f32(p, "Duty").unwrap_or(effect.duty);
            effect.frequency = get_f32(p, "Frequency").unwrap_or(effect.frequency);
            effect.drive = get_f32(p, "Drive").unwrap_or(effect.drive);
            effect.tone = get_f32(p, "Tone").unwrap_or(effect.tone);
            effect.threshold = get_f32(p, "Threshold").unwrap_or(effect.threshold);
            effect.ratio = get_f32(p, "Ratio").unwrap_or(effect.ratio);
            effect.attack = get_f32(p, "Attack").unwrap_or(effect.attack);
            effect.release = get_f32(p, "Release").unwrap_or(effect.release);
            effect.gain_makeup = get_f32(p, "GainMakeup").unwrap_or(effect.gain_makeup);
            Component::SoundEffect(effect)
        }
        _ => unreachable!("class routed to the audio property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::Audio {
            doppler_scale,
            distance_factor,
            rolloff_scale,
            ambient_reverb,
            respect_filtering_enabled,
            master_volume,
            listener,
        } => {
            p.insert("DopplerScale", PropVal::Float(*doppler_scale));
            p.insert("DistanceFactor", PropVal::Float(*distance_factor));
            p.insert("RolloffScale", PropVal::Float(*rolloff_scale));
            p.insert("AmbientReverb", PropVal::Token(*ambient_reverb as u32));
            p.insert(
                "RespectFilteringEnabled",
                PropVal::Bool(*respect_filtering_enabled),
            );
            p.insert("MasterVolume", PropVal::Float(*master_volume));
            p.insert("Listener", PropVal::Ref(*listener));
        }
        Component::Sound(v) => {
            p.insert("PlayOnRemove", PropVal::Bool(v.play_on_remove));
            p.insert("Asset", PropVal::Content(v.sound_id.clone()));
            p.insert("Volume", PropVal::Float(v.volume));
            p.insert("PlaybackSpeed", PropVal::Float(v.pitch));
            p.insert("Looped", PropVal::Bool(v.looped));
            p.insert("Playing", PropVal::Bool(v.is_playing));
            p.insert("PlaybackPosition", PropVal::Float(v.time_position));
            p.insert("Duration", PropVal::Float(v.sound_length));
            p.insert("RolloffMinDistance", PropVal::Float(v.min_distance));
            p.insert("RolloffMaxDistance", PropVal::Float(v.max_distance));
            p.insert("RollOffMode", PropVal::Token(u32::from(v.rolloff_mode)));
            p.insert("SoundGroup", PropVal::Ref(v.sound_group));
        }
        Component::SoundGroup(v) => {
            p.insert("Volume", PropVal::Float(v.volume));
            p.insert("SendTo", PropVal::Ref(v.send_to));
            p.insert("SendLevel", PropVal::Float(v.send_level));
            p.insert("DuckedBy", PropVal::Ref(v.ducked_by));
            p.insert("DuckAmount", PropVal::Float(v.duck_amount));
            p.insert("DuckAttack", PropVal::Float(v.duck_attack));
            p.insert("DuckRelease", PropVal::Float(v.duck_release));
        }
        Component::SoundEffect(v) => {
            p.insert("Enabled", PropVal::Bool(v.enabled));
            p.insert("Priority", PropVal::Int(v.priority));
            p.insert("Depth", PropVal::Float(v.depth));
            p.insert("Rate", PropVal::Float(v.rate));
            p.insert("Mix", PropVal::Float(v.mix));
            p.insert("Delay", PropVal::Float(v.delay));
            p.insert("Decay", PropVal::Float(v.decay));
            p.insert("DryLevel", PropVal::Float(v.dry_level));
            p.insert("WetLevel", PropVal::Float(v.wet_level));
            p.insert("Feedback", PropVal::Float(v.feedback));
            p.insert("LowGain", PropVal::Float(v.low_gain));
            p.insert("MidGain", PropVal::Float(v.mid_gain));
            p.insert("HighGain", PropVal::Float(v.high_gain));
            p.insert("LowFrequency", PropVal::Float(v.low_frequency));
            p.insert("MidFrequency", PropVal::Float(v.mid_frequency));
            p.insert("HighFrequency", PropVal::Float(v.high_frequency));
            p.insert("Octave", PropVal::Float(v.octave));
            p.insert("Duty", PropVal::Float(v.duty));
            p.insert("Frequency", PropVal::Float(v.frequency));
            p.insert("Drive", PropVal::Float(v.drive));
            p.insert("Tone", PropVal::Float(v.tone));
            p.insert("Threshold", PropVal::Float(v.threshold));
            p.insert("Ratio", PropVal::Float(v.ratio));
            p.insert("Attack", PropVal::Float(v.attack));
            p.insert("Release", PropVal::Float(v.release));
            p.insert("GainMakeup", PropVal::Float(v.gain_makeup));
            super::keep_declared(
                &record.class,
                p,
                &[
                    "Depth",
                    "Rate",
                    "Mix",
                    "Delay",
                    "Decay",
                    "DryLevel",
                    "WetLevel",
                    "Feedback",
                    "LowGain",
                    "MidGain",
                    "HighGain",
                    "LowFrequency",
                    "MidFrequency",
                    "HighFrequency",
                    "Octave",
                    "Duty",
                    "Frequency",
                    "Drive",
                    "Tone",
                    "Threshold",
                    "Ratio",
                    "Attack",
                    "Release",
                    "GainMakeup",
                ],
            );
        }
        _ => unreachable!("component routed to the audio property codec"),
    }
}
