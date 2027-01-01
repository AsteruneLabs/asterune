use std::collections::{HashMap, HashSet};

use crate::app::asset_loader::{AssetKind, Decoded, Fetch};
use crate::app::state::EngineState;
use crate::assets::textures::particles::SHEETS;
use crate::render;
use crate::render::{MAX_RIBBON_POINTS, RIBBON_PLAIN_TEXTURE};

impl EngineState {
    pub(super) fn update_custom_particle_texture_sources(&mut self, sources: Vec<(u32, String)>) {
        for (key, source) in sources {
            if key == 0 || self.effects.batcher.has_texture(key) {
                continue;
            }
            if let Fetch::Ready(Decoded::Pixels { rgba, size }) =
                self.asset_loader.request(AssetKind::Particle, &source)
            {
                self.effects
                    .batcher
                    .insert_texture(&self.gfx, key, rgba, *size);
                self.effects.custom_texture_keys.insert(key);
            }
        }
    }

    #[cfg(feature = "particles")]
    pub(super) fn update_particle_meshes(&mut self, sources: Vec<(u32, String)>) {
        for (key, source) in sources {
            if key == 0 || self.effects.batcher.has_mesh(key) {
                continue;
            }
            if let Fetch::Ready(Decoded::Mesh {
                vertices, indices, ..
            }) = self.asset_loader.request(AssetKind::Mesh, &source)
            {
                let geometry = crate::render::Geometry::new(&self.gfx, vertices, indices);
                self.effects.batcher.insert_mesh(key, geometry);
                self.effects.particle_mesh_keys.insert(key);
                let white = crate::particle_sim::MESH_PARTICLE_WHITE;
                if !self.effects.batcher.has_texture(white) {
                    self.effects
                        .batcher
                        .insert_texture(&self.gfx, white, &[255; 4], 1);
                }
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct TrailHistory {
    samples: std::collections::VecDeque<crate::render::TrailSample>,
    travelled: f32,
}

impl EngineState {
    pub(super) fn sync_ribbons(&mut self, dt: f32) {
        use asterune_game_core::instance::InstanceComponent;

        use crate::render::{RibbonAnchor, RibbonInput, TrailSample};

        self.effects.ribbon_clock += dt.max(0.0);
        let now = self.effects.ribbon_clock;
        let eye = self.camera.eye_position();
        let world = self.world.borrow();
        let anchor = |id: Option<u64>| -> Option<RibbonAnchor> {
            let id = id?;
            world.world_object(id)?;
            let pose = world.world_pose(id)?;
            Some(RibbonAnchor::new(pose.position, pose.rotation))
        };
        let mut inputs = Vec::new();
        let mut live_trails = HashSet::new();
        let mut sources = Vec::new();
        for node in world.visual_effects() {
            let mut texture = |texture: &str, sources: &mut Vec<(u32, String)>| {
                let key = self.effects.texture_ids.intern(texture);
                if key == 0 {
                    return RIBBON_PLAIN_TEXTURE;
                }
                sources.push((key, texture.to_owned()));
                if self.effects.custom_texture_keys.contains(&key) {
                    key
                } else {
                    RIBBON_PLAIN_TEXTURE
                }
            };
            match &node.component {
                InstanceComponent::Beam(beam) if beam.enabled => {
                    let Some(points) = render::beam_in(&world, beam) else {
                        continue;
                    };
                    inputs.push(RibbonInput {
                        points,
                        texture: texture(&beam.texture, &mut sources),
                        face_camera: beam.face_camera,
                        emission: beam.light_emission,
                        influence: beam.light_influence,
                        scroll: now * beam.texture_speed,
                        z_offset: beam.z_offset,
                        on_top: false,
                    });
                }
                InstanceComponent::Trail(trail) => {
                    live_trails.insert(node.id);
                    let history = self.effects.trails.entry(node.id).or_default();
                    let lifetime = trail.lifetime.max(1e-3);
                    while history
                        .samples
                        .front()
                        .is_some_and(|sample| now - sample.time > lifetime)
                    {
                        history.samples.pop_front();
                    }
                    let head = trail
                        .enabled
                        .then(|| Some((anchor(trail.attachment0)?, anchor(trail.attachment1)?)))
                        .flatten();
                    let mut samples: Vec<TrailSample> = history.samples.iter().copied().collect();
                    if let Some((start, end)) = head {
                        let middle = (start.position + end.position) * 0.5;
                        let moved = history.samples.back().map_or(f32::INFINITY, |last| {
                            middle.distance((last.start + last.end) * 0.5)
                        });
                        let travelled =
                            history.travelled + if moved.is_finite() { moved } else { 0.0 };
                        let sample = TrailSample {
                            start: start.position,
                            end: end.position,
                            time: now,
                            travelled,
                        };
                        if moved >= trail.min_length.max(0.01) {
                            history.samples.push_back(sample);
                            history.travelled = travelled;
                            if history.samples.len() > MAX_RIBBON_POINTS {
                                history.samples.pop_front();
                            }
                            samples.push(sample);
                        } else {
                            samples.push(sample);
                        }
                    }
                    if samples.len() < 2 {
                        continue;
                    }
                    inputs.push(RibbonInput {
                        points: render::trail_points(trail, &samples, now),
                        texture: texture(&trail.texture, &mut sources),
                        face_camera: trail.face_camera,
                        emission: trail.light_emission,
                        influence: trail.light_influence,
                        scroll: 0.0,
                        z_offset: 0.0,
                        on_top: false,
                    });
                }
                _ => {}
            }
        }
        inputs.extend(super::gizmos::gizmo_ribbons(&world));
        drop(world);
        self.effects.trails.retain(|id, _| live_trails.contains(id));
        self.update_custom_particle_texture_sources(sources);
        self.gfx.set_ribbons(&inputs, eye);
    }
}

pub(crate) const BUILTIN_PARTICLE_TEXTURE_KEYS: u32 = 1 + SHEETS.len() as u32;

#[derive(Default)]
pub(crate) struct ParticleTextureIds {
    ids: HashMap<String, u32>,
}

impl ParticleTextureIds {
    pub(crate) fn intern(&mut self, source: &str) -> u32 {
        let trimmed = source.trim();
        if trimmed.is_empty() {
            return 0;
        }
        if let Some(id) = self.ids.get(trimmed) {
            return *id;
        }
        let id = BUILTIN_PARTICLE_TEXTURE_KEYS + self.ids.len() as u32;
        self.ids.insert(trimmed.to_owned(), id);
        id
    }

    pub(crate) fn clear(&mut self) {
        self.ids.clear();
    }
}
