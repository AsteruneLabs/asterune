use asterune_audio::routing;
use asterune_audio::routing::{PcmData, StreamBuffer};
use asterune_game_core::World;
use asterune_game_core::assets::SCHEME;
use asterune_game_core::audio::{AudioStream, PcmSamples};
use asterune_game_core::instance::{
    ClassId, ComponentClass, InstanceComponent, SoundEffectComponent,
};
use glam::Vec3;

use crate::app::state::EngineState;
use crate::assets::sounds;

impl EngineState {
    pub(super) fn update_listener(&mut self, underwater: bool, dt: f32) {
        let camera_right = self.camera.forward().cross(Vec3::Y).normalize_or(Vec3::X);
        let (listener_position, listener_right, sound_settings) = {
            let world = self.world.borrow();
            let sound = world
                .data_model
                .get_service(ClassId::Audio)
                .and_then(|id| world.node(id))
                .and_then(|node| match &node.component {
                    InstanceComponent::Audio(value) => Some(value),
                    _ => None,
                });
            let mut settings =
                sound.map_or_else(asterune_audio::SoundServiceSettings::default, |sound| {
                    asterune_audio::SoundServiceSettings {
                        doppler_scale: sound.doppler_scale,
                        distance_factor: sound.distance_factor,
                        rolloff_scale: sound.rolloff_scale,
                        ambient_reverb: sound.ambient_reverb,
                        master_volume: sound.master_volume,
                    }
                });
            if let Some(reverb) = world.environment_blend().reverb {
                settings.ambient_reverb = reverb;
            }
            let position = sound
                .and_then(|sound| sound.listener)
                .and_then(|id| world.world_pose(id))
                .map_or_else(|| self.camera.eye_position(), |pose| pose.position);
            let right = camera_right;
            (position, right, settings)
        };
        self.sound.mixer.update_sound_service(sound_settings);
        self.sound.mixer.update_listener(
            listener_position.to_array(),
            listener_right.to_array(),
            underwater,
        );
        self.sound.water.update(
            &self.world.borrow(),
            listener_position,
            dt,
            &mut self.sound.mixer,
        );
        self.sync_sounds();
        self.sync_videos();
    }

    pub(super) fn sync_sounds(&mut self) {
        use asterune_game_core::instance::InstanceComponent;
        self.world
            .borrow_mut()
            .set_audio_time(self.sound.mixer.time());
        self.sync_audio_groups();
        struct SoundSync {
            id: u64,
            sound_id: String,
            pcm: Option<std::sync::Arc<PcmSamples>>,
            stream: Option<std::sync::Arc<AudioStream>>,
            group: Option<u64>,
            play_at: Option<f64>,
            volume: f32,
            pitch: f32,
            looped: bool,
            is_playing: bool,
            time_position: f32,
            sound_length: f32,
            min_distance: f32,
            max_distance: f32,
            rolloff_mode: u8,
            group_volume: f32,
            effects: Vec<asterune_audio::SoundEffectSettings>,
            emitter_position: Option<[f32; 3]>,
            emitter_velocity: [f32; 3],
            generations: (u64, u64, u64, u64),
        }
        let world = self.world.borrow();
        let sound_ids = world.instances().component_ids(ComponentClass::Sound);
        if sound_ids.is_empty() && self.sound.generations.is_empty() {
            return;
        }
        let live = sound_ids
            .iter()
            .filter_map(|id| {
                let node = world.node(*id)?;
                let InstanceComponent::Sound(sound) = &node.component else {
                    return None;
                };
                let parent_part = if sound.is_playing {
                    node.parent.and_then(|parent| world.collider_motion(parent))
                } else {
                    None
                };
                let emitter_position = parent_part.map(|part| part.pose.position.to_array());
                let emitter_velocity = parent_part
                    .map(|part| part.linear.to_array())
                    .unwrap_or([0.0; 3]);
                let group_volume = sound
                    .sound_group
                    .and_then(|id| {
                        world.node(id).and_then(|node| match &node.component {
                            InstanceComponent::SoundGroup(group) => Some(group.volume),
                            _ => None,
                        })
                    })
                    .unwrap_or(1.0);
                let effects = voice_effects(&world, node.id, sound.sound_group, &self.sound.groups);
                let effect_signature = sound_effect_signature(&effects);
                Some(SoundSync {
                    id: node.id,
                    sound_id: sound.sound_id.clone(),
                    pcm: sound.pcm.clone(),
                    stream: sound
                        .stream
                        .as_ref()
                        .map(|stream| std::sync::Arc::clone(&stream.0)),
                    group: sound.sound_group,
                    play_at: sound.play_at,
                    volume: sound.volume,
                    pitch: sound.pitch,
                    looped: sound.looped,
                    is_playing: sound.is_playing,
                    time_position: sound.time_position,
                    sound_length: sound.sound_length,
                    min_distance: sound.min_distance,
                    max_distance: sound.max_distance,
                    rolloff_mode: sound.rolloff_mode,
                    group_volume,
                    effects,
                    emitter_position,
                    emitter_velocity,
                    generations: (
                        sound.playback_generation,
                        sound.pause_generation,
                        sound.stop_generation,
                        effect_signature,
                    ),
                })
            })
            .collect::<Vec<_>>();
        drop(world);

        {
            let mut world = self.world.borrow_mut();
            for sound in &live {
                if sound.sound_length > 0.0 || sound.pcm.is_some() || sound.stream.is_some() {
                    continue;
                }
                let Some(source) = sound_source(&sound.sound_id) else {
                    continue;
                };
                let Some(node) = world.node_mut(sound.id) else {
                    continue;
                };
                let InstanceComponent::Sound(component) = &mut node.component else {
                    continue;
                };
                if component.sound_length > 0.0 {
                    continue;
                }
                let duration = match source {
                    asterune_audio::SoundSource::Path(path) => asterune_audio::probe_file(&path)
                        .ok()
                        .and_then(|metadata| metadata.duration_seconds),
                    asterune_audio::SoundSource::Builtin(name) => sounds::lookup(name)
                        .and_then(|(_, bytes)| asterune_audio::duration_of_bytes(bytes)),
                    asterune_audio::SoundSource::Bytes(bytes) => {
                        asterune_audio::duration_of_bytes(&bytes)
                    }
                    asterune_audio::SoundSource::Pcm(_)
                    | asterune_audio::SoundSource::Stream(_) => None,
                };
                if let Some(duration) = duration {
                    component.sound_length = duration as f32;
                }
            }
        }

        let live_ids = live
            .iter()
            .map(|sound| sound.id)
            .collect::<std::collections::HashSet<_>>();
        let stale = self
            .sound
            .generations
            .keys()
            .copied()
            .filter(|id| !live_ids.contains(id))
            .collect::<Vec<_>>();
        for id in stale {
            self.sound.generations.remove(&id);
            self.sound.mixer.stop_sound(id);
        }

        self.pump_audio_streams(
            &live
                .iter()
                .filter_map(|sound| sound.stream.clone())
                .collect::<Vec<_>>(),
        );
        for sound in live {
            let previous = self
                .sound
                .generations
                .get(&sound.id)
                .copied()
                .unwrap_or_default();
            let started = sound.is_playing
                && (sound.generations.0 != previous.0 || sound.generations.3 != previous.3);
            if !started && sound.generations.2 != previous.2 {
                self.sound.mixer.stop_sound(sound.id);
            } else if !started && sound.generations.1 != previous.1 {
                self.sound.mixer.pause_sound(sound.id);
            } else if started {
                let source = match (&sound.pcm, &sound.stream) {
                    (Some(pcm), _) => Some(asterune_audio::SoundSource::Pcm(PcmData {
                        sample_rate: pcm.sample_rate,
                        channels: pcm.channels,
                        samples: std::sync::Arc::clone(&pcm.samples),
                    })),
                    (None, Some(stream)) => self
                        .sound
                        .streams
                        .get(&(std::sync::Arc::as_ptr(stream) as usize))
                        .cloned()
                        .map(asterune_audio::SoundSource::Stream),
                    (None, None) => sound_source(&sound.sound_id),
                };
                if let Some(source) = source {
                    self.sound.mixer.play_sound(asterune_audio::SoundPlayback {
                        id: sound.id,
                        source,
                        volume: sound.volume,
                        pitch: sound.pitch,
                        looped: sound.looped,
                        time_position: sound.time_position,
                        emitter_position: sound.emitter_position,
                        emitter_velocity: sound.emitter_velocity,
                        min_distance: sound.min_distance,
                        max_distance: sound.max_distance,
                        rolloff_mode: sound.rolloff_mode,
                        group_volume: sound.group_volume,
                        effects: sound.effects,
                        group: sound.group,
                        start_at: sound.play_at,
                    });
                }
            } else if sound.is_playing {
                self.sound.mixer.update_sound(asterune_audio::SoundUpdate {
                    id: sound.id,
                    volume: sound.volume,
                    pitch: sound.pitch,
                    emitter_position: sound.emitter_position,
                    emitter_velocity: sound.emitter_velocity,
                    min_distance: sound.min_distance,
                    max_distance: sound.max_distance,
                    rolloff_mode: sound.rolloff_mode,
                    group_volume: sound.group_volume,
                    effects: sound.effects,
                });
            }
            self.sound.generations.insert(sound.id, sound.generations);
        }
    }
}

impl EngineState {
    fn sync_audio_groups(&mut self) {
        use asterune_audio::routing::{DuckSettings, GroupSettings};
        use asterune_game_core::instance::InstanceComponent;
        let groups: Vec<GroupSettings> = {
            let world = self.world.borrow();
            let instances = world.instances();
            let is_group = |id: u64| {
                instances
                    .get(id)
                    .is_some_and(|node| matches!(node.component, InstanceComponent::SoundGroup(_)))
            };
            instances
                .component_ids(ComponentClass::Sound)
                .iter()
                .filter_map(|id| {
                    let node = instances.get(*id)?;
                    let InstanceComponent::SoundGroup(group) = &node.component else {
                        return None;
                    };
                    Some(GroupSettings {
                        id: node.id,
                        parent: node.parent.filter(|parent| is_group(*parent)),
                        volume: group.volume,
                        send: group
                            .send_to
                            .filter(|target| is_group(*target))
                            .map(|target| (target, group.send_level)),
                        duck: group
                            .ducked_by
                            .filter(|source| is_group(*source))
                            .map(|source| DuckSettings {
                                source,
                                amount: group.duck_amount,
                                attack: group.duck_attack,
                                release: group.duck_release,
                            }),
                        effects: sound_effect_chain(&world, node.id, None),
                    })
                })
                .collect()
        };
        if groups != self.sound.groups {
            if routing::structure_of(&groups) != routing::structure_of(&self.sound.groups) {
                let world = self.world.borrow();
                self.sound.generations.retain(|id, _| {
                    world.node(*id).is_some_and(|node| {
                        matches!(&node.component, InstanceComponent::Sound(sound) if sound.sound_group.is_none())
                    })
                });
            }
            self.sound.mixer.set_groups(groups.clone());
            self.sound.groups = groups;
        }
    }

    fn pump_audio_streams(&mut self, streams: &[std::sync::Arc<AudioStream>]) {
        let live: std::collections::HashSet<usize> = streams
            .iter()
            .map(|stream| std::sync::Arc::as_ptr(stream) as usize)
            .collect();
        self.sound.streams.retain(|key, _| live.contains(key));
        for stream in streams {
            let key = std::sync::Arc::as_ptr(stream) as usize;
            let buffer = self
                .sound
                .streams
                .entry(key)
                .or_insert_with(|| StreamBuffer::new(stream.sample_rate, stream.channels));
            let (clear, pending) = stream.take_update();
            if clear {
                buffer.clear();
            }
            if !pending.is_empty() {
                buffer.push(&pending);
            }
            stream.report(
                buffer.queued_seconds(),
                buffer.played_seconds(),
                buffer.starved_seconds(),
            );
        }
    }
}

fn voice_effects(
    world: &World,
    sound_id: u64,
    group_id: Option<u64>,
    groups: &[asterune_audio::routing::GroupSettings],
) -> Vec<asterune_audio::SoundEffectSettings> {
    let fallback = group_id.filter(|id| {
        groups
            .iter()
            .any(|group| group.send.is_some_and(|(target, _)| target == *id))
    });
    sound_effect_chain(world, sound_id, fallback)
}

fn sound_effect_chain(
    world: &World,
    sound_id: u64,
    group_id: Option<u64>,
) -> Vec<asterune_audio::SoundEffectSettings> {
    use asterune_game_core::instance::InstanceComponent;

    let mut effects = Vec::new();
    for owner in group_id.into_iter().chain(std::iter::once(sound_id)) {
        for child in world.instances().children(owner) {
            let Some(node) = world.node(child) else {
                continue;
            };
            let InstanceComponent::SoundEffect(effect) = &node.component else {
                continue;
            };
            if let Some(settings) = sound_effect_settings(node.class, effect)
                && settings.enabled
            {
                effects.push(settings);
            }
        }
    }
    effects.sort_by_key(|effect| effect.priority);
    effects
}

fn sound_effect_settings(
    class: asterune_game_core::instance::ClassId,
    effect: &SoundEffectComponent,
) -> Option<asterune_audio::SoundEffectSettings> {
    use asterune_game_core::instance::ClassId;
    let kind = match class {
        ClassId::ChorusSoundEffect => asterune_audio::SoundEffectKind::Chorus,
        ClassId::EchoSoundEffect => asterune_audio::SoundEffectKind::Echo,
        ClassId::EqualizerSoundEffect => asterune_audio::SoundEffectKind::Equalizer,
        ClassId::FlangeSoundEffect => asterune_audio::SoundEffectKind::Flange,
        ClassId::PitchShiftSoundEffect => asterune_audio::SoundEffectKind::PitchShift,
        ClassId::TremoloSoundEffect => asterune_audio::SoundEffectKind::Tremolo,
        ClassId::DistortionSoundEffect => asterune_audio::SoundEffectKind::Distortion,
        ClassId::CompressorSoundEffect => asterune_audio::SoundEffectKind::Compressor,
        _ => return None,
    };
    Some(asterune_audio::SoundEffectSettings {
        kind,
        enabled: effect.enabled,
        priority: effect.priority,
        depth: effect.depth,
        rate: effect.rate,
        mix: effect.mix,
        delay: effect.delay,
        decay: effect.decay,
        dry_level: effect.dry_level,
        wet_level: effect.wet_level,
        feedback: effect.feedback,
        low_gain: effect.low_gain,
        mid_gain: effect.mid_gain,
        high_gain: effect.high_gain,
        low_frequency: effect.low_frequency,
        mid_frequency: effect.mid_frequency,
        high_frequency: effect.high_frequency,
        octave: effect.octave,
        duty: effect.duty,
        frequency: effect.frequency,
        drive: effect.drive,
        tone: effect.tone,
        threshold: effect.threshold,
        ratio: effect.ratio,
        attack: effect.attack,
        release: effect.release,
        gain_makeup: effect.gain_makeup,
    })
}

fn sound_effect_signature(effects: &[asterune_audio::SoundEffectSettings]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for effect in effects {
        hash = hash_u64(hash, effect.kind as u64);
        hash = hash_u64(hash, effect.enabled as u64);
        hash = hash_u64(hash, effect.priority as u32 as u64);
        for value in [
            effect.depth,
            effect.rate,
            effect.mix,
            effect.delay,
            effect.decay,
            effect.dry_level,
            effect.wet_level,
            effect.feedback,
            effect.low_gain,
            effect.mid_gain,
            effect.high_gain,
            effect.low_frequency,
            effect.mid_frequency,
            effect.high_frequency,
            effect.octave,
            effect.duty,
            effect.frequency,
            effect.drive,
            effect.tone,
            effect.threshold,
            effect.ratio,
            effect.attack,
            effect.release,
            effect.gain_makeup,
        ] {
            hash = hash_u64(hash, value.to_bits() as u64);
        }
    }
    hash
}

fn hash_u64(hash: u64, value: u64) -> u64 {
    (hash ^ value).wrapping_mul(0x100_0000_01b3)
}

fn builtin_sound_source(name: &str) -> Option<asterune_audio::SoundSource> {
    sounds::lookup(name).map(|(name, _)| asterune_audio::SoundSource::Builtin(name))
}

pub(crate) fn sound_source(sound_id: &str) -> Option<asterune_audio::SoundSource> {
    let trimmed = sound_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(name) = trimmed.strip_prefix("asterune://sound/") {
        return builtin_sound_source(name);
    }
    if trimmed.starts_with(SCHEME) {
        use asterune_game_core::assets::{self, AssetKind};
        return match assets::locate_content(trimmed) {
            Ok((path, located)) if path.kind() == AssetKind::Audio => {
                let too_large = located
                    .len()
                    .map(|len| len > AssetKind::Audio.max_bytes())
                    .unwrap_or(true);
                if too_large {
                    return None;
                }
                match located {
                    assets::Located::File(file) => Some(asterune_audio::SoundSource::Path(file)),
                    stored => match stored.read(AssetKind::Audio.max_bytes()) {
                        Ok(bytes) => Some(asterune_audio::SoundSource::Bytes(bytes)),
                        Err(error) => {
                            tracing::warn!("{trimmed}: {error}");
                            None
                        }
                    },
                }
            }
            _ => None,
        };
    }
    let path = asterune_fs::path::from_file_url(trimmed)
        .or_else(|| trimmed.strip_prefix("astasset://"))
        .unwrap_or(trimmed);
    Some(asterune_audio::SoundSource::Path(path.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bus_effects_are_applied_once() {
        use asterune_game_core::instance::ClassId;
        let mut world = World::new();
        let group = world.create_instance(ClassId::SoundGroup).unwrap();
        let sound = world.create_instance(ClassId::Sound).unwrap();
        let voice_effect = world.create_instance(ClassId::EchoSoundEffect).unwrap();
        let bus_effect = world
            .create_instance(ClassId::DistortionSoundEffect)
            .unwrap();
        world
            .try_set_instance_parent(voice_effect, Some(sound))
            .unwrap();
        world
            .try_set_instance_parent(bus_effect, Some(group))
            .unwrap();
        assert_eq!(sound_effect_chain(&world, group, None).len(), 1);
        let effects = voice_effects(&world, sound, Some(group), &[]);
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].kind, asterune_audio::SoundEffectKind::Echo);
    }

    #[test]
    fn sound_source_resolves_library_and_paths() {
        let builtin = |id: &str| match sound_source(id) {
            Some(asterune_audio::SoundSource::Builtin(name)) => Some(name),
            _ => None,
        };
        assert_eq!(
            builtin("asterune://sound/footstep/grass-1"),
            Some("footstep/grass-1")
        );
        assert_eq!(builtin("example://sounds/action_jump.mp3"), None);
        assert!(sound_source("asterune://sound/character/does-not-exist").is_none());
        assert!(sound_source("   ").is_none());
        assert!(matches!(
            sound_source("file:///tmp/bell.ogg"),
            Some(asterune_audio::SoundSource::Path(path)) if path == std::path::Path::new("/tmp/bell.ogg")
        ));
    }
}
