#[cfg(feature = "audio")]
use std::sync::Arc;

#[cfg(feature = "audio")]
use asterune_audio::routing::StreamBuffer;
use asterune_game_core::World;
use asterune_game_core::gui::VideoProperties;
use asterune_game_core::instance::{ClassId, ComponentClass, InstanceComponent, InstanceId};
use asterune_game_core::video::{STATUS_FAILED, STATUS_NONE};
#[cfg(feature = "audio")]
use asterune_video::AudioSink;
use asterune_video::{PlayerState, Status, VideoPlayer};

use crate::app::state::EngineState;
use crate::render::video_frames;

const STALL_FRAMES: u32 = 3;

pub(in crate::app) struct VideoEntry {
    asset: String,
    player: VideoPlayer,
    reported: bool,
    #[cfg(feature = "audio")]
    sound: Option<VideoSound>,
    last_timeline: f64,
    stalled: u32,
    drawn: Option<(u32, u32)>,
}

#[cfg(feature = "audio")]
struct VideoSound {
    #[expect(dead_code, reason = "held, not read")]
    buffer: Arc<StreamBuffer>,
    speed: f64,
}

#[cfg(feature = "audio")]
struct StreamSink(Arc<StreamBuffer>);

#[cfg(feature = "audio")]
impl AudioSink for StreamSink {
    fn push(&self, samples: &[f32]) {
        self.0.push(samples);
    }

    fn clear(&self) {
        self.0.clear();
    }

    fn queued_seconds(&self) -> f64 {
        self.0.queued_seconds()
    }

    fn played_seconds(&self) -> f64 {
        self.0.played_seconds()
    }
}

struct Wanted {
    id: InstanceId,
    video: VideoProperties,
    #[cfg(feature = "audio")]
    emitter: Option<[f32; 3]>,
    #[cfg(feature = "audio")]
    group_volume: f32,
}

impl EngineState {
    pub(super) fn sync_videos(&mut self) {
        let wanted = {
            let world = self.world.borrow();
            let ids = world.instances().component_ids(ComponentClass::Gui);
            ids.iter()
                .filter_map(|&id| {
                    let node = world.node(id)?;
                    if node.class != ClassId::VideoFrame {
                        return None;
                    }
                    let InstanceComponent::GuiObject(gui) = &node.component else {
                        return None;
                    };
                    let video = gui.video.as_deref()?;
                    if video.asset.trim().is_empty()
                        || video.status == STATUS_NONE
                        || !is_shown(&world, id)
                    {
                        return None;
                    }
                    Some(Wanted {
                        id,
                        video: video.clone(),
                        #[cfg(feature = "audio")]
                        emitter: emitter_position(&world, id),
                        #[cfg(feature = "audio")]
                        group_volume: group_volume(&world, video.sound_group),
                    })
                })
                .collect::<Vec<_>>()
        };

        if wanted.is_empty() && self.video.players.is_empty() {
            return;
        }
        let live: std::collections::HashSet<InstanceId> = wanted.iter().map(|w| w.id).collect();
        let gone: Vec<InstanceId> = self
            .video
            .players
            .keys()
            .copied()
            .filter(|id| !live.contains(id))
            .collect();
        for id in gone {
            self.drop_video(id);
        }

        let mut failures = Vec::new();
        for wanted in wanted {
            let id = wanted.id;
            if self
                .video
                .players
                .get(&id)
                .is_some_and(|entry| entry.asset != wanted.video.asset)
            {
                self.drop_video(id);
            }
            let entry = match self.video.players.entry(id) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(vacant) => {
                    let Ok(path) = asterune_game_core::video::resolve(&wanted.video.asset) else {
                        continue;
                    };
                    vacant.insert(VideoEntry {
                        asset: wanted.video.asset.clone(),
                        player: VideoPlayer::open(path),
                        reported: false,
                        #[cfg(feature = "audio")]
                        sound: None,
                        last_timeline: wanted.video.timeline(),
                        stalled: 0,
                        drawn: None,
                    })
                }
            };
            let info = match entry.player.status() {
                Status::Loading => continue,
                Status::Failed(reason) => {
                    if !entry.reported {
                        entry.reported = true;
                        failures.push((id, reason));
                    }
                    continue;
                }
                Status::Ready(info) => info,
            };
            let video = &wanted.video;
            let timeline = video.timeline();
            if video.playing && (timeline - entry.last_timeline).abs() < 1e-9 {
                entry.stalled = entry.stalled.saturating_add(1);
            } else {
                entry.stalled = 0;
            }
            entry.last_timeline = timeline;
            let advancing = video.playing && video.speed > 0.0 && entry.stalled < STALL_FRAMES;
            entry.player.update(PlayerState {
                time: timeline,
                playing: advancing,
                speed: f64::from(video.speed),
                looped: video.looped,
            });
            if let Some([w, h]) = video_frames::take_drawn(id) {
                let size = |value: f32| {
                    if value.is_finite() {
                        value.ceil().clamp(1.0, 16_384.0) as u32
                    } else {
                        u32::MAX
                    }
                };
                entry.drawn = Some((size(w), size(h)));
            }
            entry.player.set_output_size(
                entry
                    .drawn
                    .filter(|(w, h)| *w != u32::MAX && *h != u32::MAX),
            );
            if let Some(frame) = entry.player.frame(timeline) {
                video_frames::publish(id, frame);
            }

            #[cfg(feature = "audio")]
            {
                let mixer = &self.sound.mixer;
                let format = info.audio.filter(|_| advancing);
                let speed = f64::from(video.speed);
                let stale = entry
                    .sound
                    .as_ref()
                    .is_some_and(|sound| (sound.speed - speed).abs() > 1e-6);
                if (format.is_none() || stale) && entry.sound.take().is_some() {
                    mixer.stop_sound(id);
                    entry.player.set_audio_sink(None);
                }
                if let Some(format) = format {
                    if entry.sound.is_none() {
                        let rate = (f64::from(format.sample_rate) * speed).round() as u32;
                        let buffer = StreamBuffer::new(rate, format.channels);
                        mixer.play_sound(asterune_audio::SoundPlayback {
                            id,
                            source: asterune_audio::SoundSource::Stream(Arc::clone(&buffer)),
                            volume: video.volume,
                            pitch: 1.0,
                            looped: false,
                            time_position: 0.0,
                            emitter_position: wanted.emitter,
                            emitter_velocity: [0.0; 3],
                            min_distance: video.rolloff_min_distance,
                            max_distance: video.rolloff_max_distance,
                            rolloff_mode: video.rolloff_mode,
                            group_volume: wanted.group_volume,
                            effects: Vec::new(),
                            group: video.sound_group,
                            start_at: None,
                        });
                        entry
                            .player
                            .set_audio_sink(Some(Arc::new(StreamSink(Arc::clone(&buffer)))));
                        entry.sound = Some(VideoSound { buffer, speed });
                    } else {
                        mixer.update_sound(asterune_audio::SoundUpdate {
                            id,
                            volume: video.volume,
                            pitch: 1.0,
                            emitter_position: wanted.emitter,
                            emitter_velocity: [0.0; 3],
                            min_distance: video.rolloff_min_distance,
                            max_distance: video.rolloff_max_distance,
                            rolloff_mode: video.rolloff_mode,
                            group_volume: wanted.group_volume,
                            effects: Vec::new(),
                        });
                    }
                }
            }
            #[cfg(not(feature = "audio"))]
            let _ = (info, advancing, &wanted);
        }

        if !failures.is_empty() {
            let mut world = self.world.borrow_mut();
            for (id, reason) in failures {
                world.instances_mut().edit_video(id, |video| {
                    if video.status != STATUS_FAILED {
                        video.status = STATUS_FAILED;
                        video.failure = reason;
                    }
                });
            }
        }
    }

    fn drop_video(&mut self, id: InstanceId) {
        let entry = self.video.players.remove(&id);
        #[cfg(feature = "audio")]
        if entry.is_some_and(|entry| entry.sound.is_some()) {
            self.sound.mixer.stop_sound(id);
        }
        #[cfg(not(feature = "audio"))]
        drop(entry);
        video_frames::retire(id);
    }
}

fn is_shown(world: &World, id: InstanceId) -> bool {
    let mut cursor = world.node(id).and_then(|node| node.parent);
    while let Some(current) = cursor {
        let Some(node) = world.node(current) else {
            return false;
        };
        if matches!(node.class, ClassId::World | ClassId::EngineUI)
            || asterune_game_core::gui::is_player_ui(world.instances(), current)
        {
            return true;
        }
        cursor = node.parent;
    }
    false
}

#[cfg(feature = "audio")]
fn emitter_position(world: &World, id: InstanceId) -> Option<[f32; 3]> {
    let mut cursor = world.node(id).and_then(|node| node.parent);
    while let Some(current) = cursor {
        let node = world.node(current)?;
        match &node.component {
            InstanceComponent::GuiLayer(layer) => {
                if !matches!(node.class, ClassId::SurfaceGui | ClassId::BillboardGui) {
                    return None;
                }
                let host = layer.adornee.or(node.parent)?;
                return world.world_pose(host).map(|pose| pose.position.to_array());
            }
            _ => cursor = node.parent,
        }
    }
    None
}

#[cfg(feature = "audio")]
fn group_volume(world: &World, group: Option<InstanceId>) -> f32 {
    group
        .and_then(|id| world.node(id))
        .and_then(|node| match &node.component {
            InstanceComponent::SoundGroup(group) => Some(group.volume),
            _ => None,
        })
        .unwrap_or(1.0)
}
