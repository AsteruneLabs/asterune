use asterune_audio::{AudioEngine, SoundPlayback, SoundSource, SoundUpdate};
use asterune_game_core::instance::InstanceId;
use asterune_game_core::world::World;
use asterune_game_core::world::water::WaterBody;
use glam::{IVec2, Vec2, Vec3};

const FALL: &str = "water/fall";
const RIVER: &str = "water/river";
const SHORE: &str = "water/shore";
#[cfg(test)]
pub(crate) const CUES: [&str; 3] = [FALL, RIVER, SHORE];
const FALL_HEARD: f32 = 160.0;
const RIVER_HEARD: f32 = 45.0;
const SHORE_HEARD: f32 = 80.0;
const FALLS: usize = 3;
const BODIES: usize = 2;
const SILENT: f32 = 0.15;
const NO_SURF: f32 = 0.03;
const EVERY: f32 = 0.2;
const FIRST_ID: u64 = 1 << 61;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Source {
    id: u64,
    cue: &'static str,
    at: Vec3,
    volume: f32,
    near: f32,
    far: f32,
}

struct Voice {
    source: Source,
    volume: f32,
    wanted: bool,
}

#[derive(Default)]
pub(crate) struct WaterSounds {
    voices: Vec<Voice>,
    until_next: f32,
}

impl WaterSounds {
    pub(crate) fn update(&mut self, world: &World, ear: Vec3, dt: f32, mixer: &mut AudioEngine) {
        self.until_next -= dt;
        if self.until_next <= 0.0 {
            self.until_next = EVERY;
            self.follow(sources(world, ear));
        }
        let ease = 1.0 - (-dt * 4.0).exp();
        self.voices.retain_mut(|voice| {
            let Source {
                id,
                cue,
                at,
                near,
                far,
                ..
            } = voice.source;
            let goal = if voice.wanted {
                voice.source.volume
            } else {
                0.0
            };
            let new = voice.volume < 0.0;
            voice.volume = voice.volume.max(0.0);
            voice.volume += (goal - voice.volume) * ease;
            if !voice.wanted && voice.volume < 0.002 {
                mixer.stop_sound(id);
                return false;
            }
            if new {
                mixer.play_sound(SoundPlayback {
                    id,
                    source: SoundSource::Builtin(cue),
                    volume: voice.volume,
                    pitch: 1.0,
                    looped: true,
                    time_position: (id % 11) as f32,
                    emitter_position: Some(at.to_array()),
                    emitter_velocity: [0.0; 3],
                    min_distance: near,
                    max_distance: far,
                    rolloff_mode: 2,
                    group_volume: 1.0,
                    effects: Vec::new(),
                    group: None,
                    start_at: None,
                });
            } else {
                mixer.update_sound(SoundUpdate {
                    id,
                    volume: voice.volume,
                    pitch: 1.0,
                    emitter_position: Some(at.to_array()),
                    emitter_velocity: [0.0; 3],
                    min_distance: near,
                    max_distance: far,
                    rolloff_mode: 2,
                    group_volume: 1.0,
                    effects: Vec::new(),
                });
            }
            true
        });
    }

    fn follow(&mut self, sources: Vec<Source>) {
        for voice in &mut self.voices {
            voice.wanted = false;
        }
        for source in sources {
            let known = |voice: &&mut Voice| voice.source.id == source.id;
            if let Some(voice) = self.voices.iter_mut().find(known) {
                let at = voice.source.at.lerp(source.at, 0.5);
                voice.source = Source { at, ..source };
                voice.wanted = true;
            } else {
                self.voices.push(Voice {
                    source,
                    volume: -1.0,
                    wanted: true,
                });
            }
        }
    }
}

fn sources(world: &World, ear: Vec3) -> Vec<Source> {
    let mut falls = Vec::new();
    let mut beds = Vec::new();
    for body in world.waters().bodies() {
        if body.sound_volume <= 0.0 {
            continue;
        }
        falls.extend(falls_of(body));
        beds.extend(if body.surface.is_still() {
            shore_of(body, ear)
        } else {
            river_of(body, ear)
        });
    }
    let nearest = |mut from: Vec<Source>, most: usize| {
        from.retain(|source| source.at.distance(ear) < source.far);
        from.sort_by(|a, b| a.at.distance(ear).total_cmp(&b.at.distance(ear)));
        from.truncate(most);
        from
    };
    let mut heard = nearest(falls, FALLS);
    heard.extend(nearest(beds, BODIES));
    heard
}

fn voice_id(body: InstanceId, part: u32) -> u64 {
    FIRST_ID | (((body << 32) ^ u64::from(part)) & (FIRST_ID - 1))
}

fn falls_of(body: &WaterBody) -> impl Iterator<Item = Source> + '_ {
    body.surface.falls.iter().map(|fall| {
        let power = 0.01 * fall.flow * fall.drop;
        let place = fall.foot.x.to_bits() ^ fall.foot.z.to_bits().rotate_left(16);
        Source {
            id: voice_id(body.id, place | 1),
            cue: FALL,
            at: fall.foot,
            volume: (0.55 + 0.2 * power.max(1e-3).log10()).clamp(0.12, 1.0) * body.sound_volume,
            near: 2.0 + fall.half_width,
            far: FALL_HEARD * (0.6 + 0.2 * power.max(1e-2).log10()).clamp(0.25, 1.0),
        }
    })
}

fn river_of(body: &WaterBody, ear: Vec3) -> Option<Source> {
    let mut nearest: Option<(f32, Vec3)> = None;
    let (mut loud, mut total) = (0.0, 0.0);
    samples_about(body, ear, RIVER_HEARD, |at, _, _| {
        let Some(point) = body.surface.sample(at) else {
            return;
        };
        let speed = point.velocity.length();
        if speed < SILENT {
            return;
        }
        let place = at.as_vec2() * body.surface.cell;
        let here = Vec3::new(place.x, point.surface, place.y);
        let distance = here.distance(ear);
        if distance > RIVER_HEARD {
            return;
        }
        if nearest.is_none_or(|(least, _)| distance < least) {
            nearest = Some((distance, here));
        }
        let weight = 1.0 / (distance * distance + 9.0);
        loud += weight * (speed * 0.22 + point.foam * 0.6);
        total += weight;
    });
    let (_, at) = nearest?;
    Some(Source {
        id: voice_id(body.id, 0),
        cue: RIVER,
        at,
        volume: (loud / total).clamp(0.05, 0.9) * body.sound_volume,
        near: 2.5,
        far: RIVER_HEARD,
    })
}

fn shore_of(body: &WaterBody, ear: Vec3) -> Option<Source> {
    let height = body.look.wave_size;
    if height < NO_SURF {
        return None;
    }
    const AT_SHORE: f32 = 1.0;
    let mut nearest: Option<(f32, Vec3)> = None;
    samples_about(body, ear, SHORE_HEARD, |at, index, shore| {
        if shore.is_none_or(|times| times[index] > AT_SHORE) {
            return;
        }
        let place = at.as_vec2() * body.surface.cell;
        let here = Vec3::new(place.x, body.surface.level, place.y);
        let distance = here.distance(ear);
        if nearest.is_none_or(|(least, _)| distance < least) {
            nearest = Some((distance, here));
        }
    });
    let (_, at) = nearest?;
    Some(Source {
        id: voice_id(body.id, 0),
        cue: SHORE,
        at,
        volume: (height * 3.5).clamp(0.08, 0.9) * body.sound_volume,
        near: 6.0,
        far: SHORE_HEARD,
    })
}

fn samples_about<'a>(
    body: &'a WaterBody,
    ear: Vec3,
    reach: f32,
    mut look: impl FnMut(IVec2, usize, Option<&'a [f32]>),
) {
    let side = body.surface.block_side();
    let across = (side / body.surface.cell).round() as i32;
    let flat = Vec2::new(ear.x, ear.z);
    for (&block, water) in &body.surface.blocks {
        let low = block.as_vec2() * side;
        if flat.clamp(low, low + side).distance(flat) > reach {
            continue;
        }
        let shore = water.shore.as_ref().map(|times| times.as_slice());
        for index in 0..across * across {
            let at = block * across + IVec2::new(index % across, index / across);
            look(at, index as usize, shore);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use asterune_core_types::terrain::water::{
        WATER_BLOCK, WATER_BLOCK_SAMPLES, WaterBlock, WaterFall, WaterFlow, WaterSurface,
    };
    use asterune_game_core::instance::object::WaterForm;

    use super::*;

    fn body(surface: WaterSurface) -> WaterBody {
        WaterBody {
            id: 7,
            form: WaterForm::River,
            look: Default::default(),
            sound_volume: 1.0,
            surface: Arc::new(surface),
            version: 1,
            spilt: false,
            footing: 1,
            waves: None,
        }
    }

    fn brook(speed: f32) -> WaterBody {
        let mut bed = Box::new([f32::INFINITY; WATER_BLOCK_SAMPLES]);
        let mut velocity = Box::new([[0.0; 2]; WATER_BLOCK_SAMPLES]);
        for index in 0..WATER_BLOCK_SAMPLES {
            if (4..=8).contains(&(index as i32 / WATER_BLOCK)) {
                bed[index] = 0.0;
                velocity[index] = [speed, 0.0];
            }
        }
        let flow = WaterFlow {
            surface: Box::new([1.0; WATER_BLOCK_SAMPLES]),
            velocity,
            foam: Box::new([0; WATER_BLOCK_SAMPLES]),
        };
        let mut surface = WaterSurface::none(0.5);
        surface.blocks.insert(
            IVec2::ZERO,
            Arc::new(WaterBlock {
                bed,
                flow: Some(flow),
                shore: None,
            }),
        );
        body(surface)
    }

    #[test]
    fn river_audio_uses_nearest_bank() {
        let ear = Vec3::new(5.0, 1.0, -6.0);
        let heard = river_of(&brook(2.0), ear).unwrap();
        assert_eq!(heard.at, Vec3::new(5.0, 1.0, 2.0));
        assert_eq!(river_of(&brook(2.0), ear - Vec3::Z * 60.0), None);
    }

    #[test]
    fn water_volume_scales_with_speed() {
        let ear = Vec3::new(5.0, 1.0, -6.0);
        let volume = |speed| river_of(&brook(speed), ear).map(|heard| heard.volume);
        assert_eq!(volume(0.05), None);
        assert!(volume(3.0) > volume(1.0));
    }

    #[test]
    fn higher_falls_are_louder_and_carry_farther() {
        let fall = |drop| {
            let mut surface = WaterSurface::none(0.5);
            surface.falls.push(WaterFall {
                foot: Vec3::ZERO,
                down: Vec3::X,
                half_width: 2.0,
                drop,
                flow: 10.0,
            });
            let body = body(surface);
            falls_of(&body).next().unwrap()
        };
        let (low, high) = (fall(1.5), fall(20.0));
        assert!(high.volume > low.volume && high.far > low.far);
    }

    #[test]
    fn breaking_waves_require_shore_contact() {
        let mut shore = Box::new([20.0; WATER_BLOCK_SAMPLES]);
        shore[3] = 0.0;
        let mut surface = WaterSurface::none(1.0);
        surface.level = 4.0;
        surface.blocks.insert(
            IVec2::ZERO,
            Arc::new(WaterBlock {
                bed: Box::new([0.0; WATER_BLOCK_SAMPLES]),
                flow: None,
                shore: Some(shore),
            }),
        );
        let mut sea = body(surface);
        sea.look.wave_size = 0.2;
        let ear = Vec3::new(12.0, 5.0, 12.0);
        assert_eq!(shore_of(&sea, ear).unwrap().at, Vec3::new(3.0, 4.0, 0.0));
        sea.look.wave_size = 0.0;
        assert_eq!(shore_of(&sea, ear), None);
    }
}
