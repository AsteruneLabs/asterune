use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use asterune_game_core::instance::object::{Geometry, Shape};
use asterune_game_core::instance::{InstanceComponent, ParticleComponent, geometry};
use asterune_game_core::world::World;
use glam::{Mat4, Quat, Vec3};

use crate::app::ParticleTextureIds;
use crate::color::srgb_to_linear;
use crate::render::effects::{
    BlendMode, EffectParams, Emitter, Flipbook, Particle, ParticleKind, build_emitters,
    collide_particles, dying_sub_spawns, explosion_emitters, update_particles,
};
use crate::render::{
    BoundingSphere, Frustum, Gfx, GpuAttractor, GpuEmitterBook, GpuEmitterInput, GpuEmitterKey,
    GpuEmitterStyle, GpuParticleCollider, MAX_PARTICLE_COLLIDERS, PARTICLE_SURFACE_POINTS,
    ParticleBatcher, StaticInstance,
};
use crate::water_spray::WaterSpray;
use crate::{render, settings};

type IdMap<V> = HashMap<u64, V, asterune_game_core::instance::BuildIdHasher>;
type IdSet = HashSet<u64, asterune_game_core::instance::BuildIdHasher>;

#[derive(Default)]
pub(crate) struct ParticleSim {
    curves: ParticleCurveCache,
    surfaces: IdMap<(u64, Arc<Vec<[f32; 8]>>)>,
    emitters: IdMap<Vec<Emitter>>,
    pub(crate) particles: Vec<Particle>,
    anchors: IdMap<(Vec3, Quat)>,
    seen_explosions: IdSet,
    requests: IdMap<(u32, u32)>,
    explosion_carry: IdMap<f32>,
    gpu_emitters: GpuEmitterBook,
    linger: f32,
    mesh_keys: IdMap<(u32, bool)>,
    pub(crate) spray: WaterSpray,
}

pub(crate) const MESH_PARTICLE_WHITE: u32 = u32::MAX;

#[derive(Default)]
pub(crate) struct ParticleStep {
    pub(crate) textures: Vec<(u32, String)>,
    pub(crate) meshes: Vec<(u32, String)>,
}

impl ParticleSim {
    pub(crate) fn busy(&self) -> bool {
        !self.particles.is_empty() || self.linger > 0.0
    }

    pub(crate) fn clear(&mut self) {
        self.curves.clear();
        self.surfaces.clear();
        self.emitters.clear();
        self.anchors.clear();
        self.particles.clear();
        self.seen_explosions.clear();
        self.requests.clear();
        self.explosion_carry.clear();
        self.gpu_emitters.clear();
        self.mesh_keys.clear();
        self.spray.clear();
        self.linger = 0.0;
    }

    pub(crate) fn simulate(
        &mut self,
        world: &World,
        gfx: &mut Gfx,
        dt: f32,
        eye: Vec3,
        textures: &mut ParticleTextureIds,
        loaded: &HashSet<u32>,
        batcher: &ParticleBatcher,
    ) -> ParticleStep {
        let sprays = self.spray.emitters(world, eye);
        let gpu = gfx.gpu_particles_available();
        let gpu_meshes = gpu && gfx.gpu_mesh_particles_available();
        let limit = particle_limit();
        let mut extras: HashMap<u64, ParticleExtra> = HashMap::new();
        let mut attractors = Vec::new();
        let mut colliders = Vec::new();
        let mut surfaces: HashMap<u64, Arc<Vec<[f32; 8]>>> = HashMap::new();
        let mut collision_reaches: Vec<(Vec3, f32)> = Vec::new();
        let water = WaterSpray::textures(world);
        if gpu && !water.is_empty() {
            gfx.ready_gpu_particles();
        }
        let mut custom_texture_sources: Vec<(u32, String)> = water
            .iter()
            .map(|source| (textures.intern(source), (*source).to_owned()))
            .collect();
        let mut mesh_sources = Vec::new();
        let mut mesh_keys: IdMap<(u32, bool)> = IdMap::default();
        if gpu {
            attractors = particle_attractors(world);
        }
        let states = world
            .visual_effects()
            .filter_map(|node| {
                let InstanceComponent::Particle(value) = &node.component else {
                    return None;
                };
                let part = particle_anchor(world, node.parent)?;
                Some((node.id, node.mutation_revision(), node.parent, value, part))
            })
            .chain(sprays.iter().map(|spray| {
                let revision = u64::from(spray.emitter.speed.to_bits());
                (spray.id, revision, None, &spray.emitter, spray.anchor)
            }))
            .map(|(id, revision, parent, value, part)| {
                let preset = value.preset;
                let kind = match preset {
                    1 => ParticleKind::Fire,
                    2 => ParticleKind::Smoke,
                    3 => ParticleKind::Sparkles,
                    _ => ParticleKind::Custom,
                };
                let extra = ParticleExtra::new(
                    value,
                    value.effective_operator(world.instances()),
                    preset,
                    part.rotation,
                    parent,
                );
                if value.collision_mode != 0 && (value.world_collision || !gpu) {
                    let life = value.lifetime_range.max.max(value.lifetime_range.min);
                    let speed = value.speed_range.max.max(value.speed_range.min);
                    let fall = Vec3::from_array(value.acceleration).length() * life * life * 0.5;
                    let reach = (speed * life + fall + part.size.length()).min(256.0);
                    collision_reaches.push((part.position, reach));
                }
                if let Some(surface) = extra.surface_part
                    && let Some(object) = world.object(surface)
                    && let Some(key) = object
                        .geometry
                        .as_ref()
                        .map(Geometry::collision_key)
                        .or_else(|| object.curve().map(|curve| curve.fingerprint()))
                {
                    let points = match self.surfaces.get(&surface) {
                        Some((kept, points)) if *kept == key => points.clone(),
                        _ => {
                            let points = Arc::new(match (&object.geometry, object.curve()) {
                                (Some(owner), _) => surface_points(owner),
                                (None, Some(curve)) => curve_points(curve),
                                (None, None) => Vec::new(),
                            });
                            self.surfaces.insert(surface, (key, points.clone()));
                            points
                        }
                    };
                    surfaces.insert(id, points);
                }
                extras.insert(id, extra);
                if kind == ParticleKind::Custom
                    && let Some(mesh) = value.mesh.as_deref().filter(|mesh| !mesh.trim().is_empty())
                    && let mesh = mesh.as_str()
                {
                    let key = textures.intern(mesh);
                    if key != 0 {
                        mesh_sources.push((key, mesh.to_owned()));
                        mesh_keys.insert(id, (key, value.cast_shadow));
                    }
                }
                let custom_texture_key = if kind == ParticleKind::Custom {
                    let key = textures.intern(&value.texture);
                    if key != 0 {
                        custom_texture_sources.push((key, value.texture.clone()));
                    }
                    key
                } else {
                    0
                };
                let size = match preset {
                    1 => value.clamped_fire_size(),
                    2 => value.clamped_smoke_size(),
                    _ => value.size,
                };
                let lift = match preset {
                    1 => part.size.y * 0.35,
                    2 => part.size.y * 0.3,
                    _ => 0.0,
                };
                (
                    id,
                    EffectParams {
                        kind,
                        position: part.position + Vec3::new(0.0, lift, 0.0),
                        color: srgb_to_linear(Vec3::from_array(value.color)),
                        secondary_color: srgb_to_linear(Vec3::from_array(value.secondary_color)),
                        enabled: value.enabled,
                        rate: value.rate,
                        lifetime: value.lifetime,
                        lifetime_range: value.lifetime_range,
                        speed: value.speed,
                        speed_range: value.speed_range,
                        size,
                        heat: value.clamped_heat(),
                        opacity: value.clamped_opacity(),
                        rise_velocity: value.clamped_rise_velocity(),
                        velocity_spread: value.velocity_spread,
                        rotation_range: value.rotation_range,
                        rot_speed_range: value.rot_speed_range,
                        acceleration: Vec3::from_array(value.acceleration),
                        z_offset: value.z_offset,
                        drag: value.drag,
                        locked_to_object: value.locked_to_object,
                        velocity_inheritance: value.velocity_inheritance,
                        custom_texture_key,
                        parent_velocity: part.velocity,
                        parent_rot_velocity: part.rot_velocity,
                        emission_direction: normal_id_axis(value.emission_direction),
                        custom_curves: self.curves.get(id, revision, value),
                        parent_half_size: part.size * 0.5,
                        local_space: value.locked_to_object.then_some(id),
                        anchor_rotation: if value.locked_to_object {
                            part.rotation
                        } else {
                            Quat::IDENTITY
                        },
                    },
                )
            })
            .collect::<Vec<_>>();
        let explosions: Vec<(u64, Vec3)> = world
            .explosions()
            .map(|(id, position, _)| (id, position))
            .collect();
        if !collision_reaches.is_empty() {
            colliders = particle_colliders(world, &collision_reaches);
        }
        if self.surfaces.len() > 256 {
            self.surfaces.clear();
        }
        let live: HashSet<_> = states.iter().map(|state| state.0).collect();
        self.curves.retain(|id| live.contains(&id));
        self.emitters.retain(|id, _| live.contains(id));
        self.particles
            .retain(|particle| particle.local_space.is_none_or(|id| live.contains(&id)));
        self.anchors = states
            .iter()
            .filter_map(|(id, params)| {
                params
                    .local_space
                    .map(|_| (*id, (params.position, params.anchor_rotation)))
            })
            .collect();
        self.requests.retain(|id, _| live.contains(id));
        for (id, extra) in &mut extras {
            let seen = self
                .requests
                .insert(*id, (extra.emit_request, extra.clear_request));
            if let Some((emitted, cleared)) = seen {
                extra.burst = extra.emit_request.wrapping_sub(emitted).min(4096);
                extra.clear = extra.clear_request != cleared;
            }
        }
        for spray in &sprays {
            if let Some(extra) = extras.get_mut(&spray.id) {
                extra.burst = spray.burst;
            }
        }
        let mut inputs = Vec::new();
        let mut explosion_sites = Vec::new();
        for (id, params) in states {
            let extra = extras.get(&id).copied();
            if let Some(extra) = extra.filter(|extra| extra.preset == 4) {
                let carry = self.explosion_carry.entry(id).or_insert(0.0);
                if params.enabled {
                    *carry += params.rate.max(0.0) / 20.0 * dt;
                }
                let mut blasts = carry.floor() as u32 + u32::from(extra.burst > 0);
                *carry -= carry.floor();
                blasts = blasts.min(4);
                explosion_sites.extend(std::iter::repeat_n(params.position, blasts as usize));
                continue;
            }
            let mut templates = build_emitters(params.clone());
            let previous = self.emitters.get(&id);
            if let Some(previous) = previous {
                for (emitter, prev) in templates.iter_mut().zip(previous.iter()) {
                    emitter.inherit_state(prev);
                }
            }
            if let Some(extra) = extra.filter(|extra| extra.seed != 0)
                && (previous.is_none() || extra.clear)
            {
                for (part, emitter) in templates.iter_mut().enumerate() {
                    emitter.set_seed(
                        extra
                            .seed
                            .wrapping_add((part as u32).wrapping_mul(0x9e37_79b9)),
                    );
                }
            }
            match extra {
                Some(extra) if gpu && (gpu_meshes || !mesh_keys.contains_key(&id)) => {
                    let mesh = mesh_keys.get(&id).map(|&(key, shadow)| {
                        let (index_count, center, radius) =
                            batcher.mesh_shape(key).unwrap_or((0, Vec3::ZERO, 0.0));
                        render::GpuParticleMesh {
                            key,
                            index_count,
                            radius: center.length() + radius,
                            shadow,
                        }
                    });
                    for (part, emitter) in templates.iter_mut().enumerate() {
                        let births = emitter.births(dt) + extra.burst;
                        let custom = emitter.kind == ParticleKind::Custom;
                        let mut style = if custom {
                            extra.style
                        } else {
                            render::preset_style(emitter.kind)
                        };
                        style.sub_emitter = extra.style.sub_emitter;
                        style.sub_on_collision = extra.style.sub_on_collision;
                        style.sub_count = extra.style.sub_count;
                        style.brightness = extra.style.brightness;
                        style.volumetric_emission = extra.style.volumetric_emission;
                        if !custom {
                            style.collision_mode = extra.style.collision_mode;
                            style.bounciness = extra.style.bounciness;
                            style.collision_friction = extra.style.collision_friction;
                        }
                        let texture = if custom
                            && emitter.custom_texture_key != 0
                            && loaded.contains(&emitter.custom_texture_key)
                        {
                            emitter.custom_texture_key
                        } else if mesh.is_some() {
                            MESH_PARTICLE_WHITE
                        } else {
                            render::builtin_particle_texture(emitter.kind)
                        };
                        let frame = if emitter.local_space.is_some() {
                            Mat4::from_rotation_translation(params.anchor_rotation, params.position)
                                * Mat4::from_translation(emitter.position)
                        } else if custom {
                            Mat4::from_rotation_translation(extra.rotation, emitter.position)
                        } else {
                            Mat4::from_translation(emitter.position)
                        };
                        let life = if custom {
                            emitter.life.y
                        } else {
                            emitter.lifetime
                        };
                        let demand = (emitter.rate.max(0.0) * life.max(0.01) * 1.25).ceil() as u32
                            + extra.burst
                            + 16;
                        inputs.push(GpuEmitterInput {
                            key: GpuEmitterKey {
                                instance: id,
                                part: part as u8,
                            },
                            emitter: emitter.clone(),
                            births,
                            frame,
                            style,
                            texture,
                            clear: extra.clear,
                            demand,
                            surface: surfaces.get(&id).filter(|_| custom).cloned(),
                            mesh: mesh.filter(|_| custom),
                        });
                    }
                }
                _ => {
                    if extra.is_some_and(|extra| extra.clear) {
                        self.particles.retain(|particle| particle.source != id);
                    }
                    let (burst, brightness) =
                        extra.map_or((0, 1.0), |extra| (extra.burst, extra.style.brightness));
                    for emitter in &mut templates {
                        if let Some(extra) = extra.filter(|_| emitter.kind == ParticleKind::Custom)
                        {
                            if emitter.local_space.is_none() {
                                emitter.orientation = extra.rotation;
                            }
                            emitter.flipbook = extra.flipbook();
                            emitter.sprite_orientation = extra.style.orientation;
                            emitter.collision = extra.style.collision_mode;
                            emitter.bounciness = extra.style.bounciness;
                            emitter.collision_friction = extra.style.collision_friction;
                            emitter.sub_emitter =
                                extra.style.sub_emitter.map(|child| child.instance);
                            emitter.sub_on_collision = extra.style.sub_on_collision;
                            emitter.sub_count = extra.style.sub_count;
                        }
                        let start = self.particles.len();
                        let color = emitter.color;
                        emitter.color *= brightness;
                        emitter.emit(dt, &mut self.particles);
                        emitter.burst(burst, &mut self.particles);
                        emitter.color = color;
                        let room = start.max(limit);
                        if self.particles.len() > room {
                            self.particles.truncate(room);
                        }
                        for particle in &mut self.particles[start..] {
                            particle.source = id;
                        }
                    }
                }
            }
            self.emitters.insert(id, templates);
        }
        let emitting = self
            .emitters
            .values()
            .flatten()
            .filter(|emitter| emitter.enabled && emitter.rate > 0.0)
            .map(|emitter| emitter.lifetime.max(emitter.life.y))
            .fold(None, |most: Option<f32>, life| {
                Some(most.map_or(life, |most| most.max(life)))
            });
        self.linger = match emitting {
            Some(life) => life.max(dt),
            None if !explosion_sites.is_empty() => self.linger.max(4.0),
            None => self.linger - dt,
        };
        self.explosion_carry
            .retain(|id, _| extras.get(id).is_some_and(|extra| extra.preset == 4));
        let live_explosions: HashSet<_> = explosions.iter().map(|explosion| explosion.0).collect();
        self.seen_explosions
            .retain(|id| live_explosions.contains(id));
        for (id, position) in explosions {
            if self.seen_explosions.insert(id) {
                explosion_sites.push(position);
            }
        }
        for position in explosion_sites {
            if gpu {
                self.gpu_emitters.explode(position);
            } else {
                for mut emitter in explosion_emitters(position) {
                    emitter.emit(1.0, &mut self.particles);
                }
            }
        }
        if gpu {
            let inputs = self.gpu_emitters.finish(inputs, dt);
            gfx.set_gpu_particles(&inputs, &attractors, &colliders, eye, dt);
        } else {
            self.gpu_emitters.clear();
            gfx.set_gpu_particles(&[], &[], &[], eye, dt);
        }
        let mut spawns = Vec::new();
        if !gpu {
            dying_sub_spawns(&self.particles, dt, &mut spawns);
        }
        update_particles(&mut self.particles, dt);
        if !gpu {
            collide_particles(&mut self.particles, &colliders, &mut spawns);
            self.spawn_sub_particles(&spawns, limit);
        }
        if self.particles.len() > limit {
            self.particles.drain(0..self.particles.len() - limit);
        }
        self.mesh_keys = mesh_keys;
        ParticleStep {
            textures: custom_texture_sources,
            meshes: mesh_sources,
        }
    }

    fn spawn_sub_particles(&mut self, spawns: &[crate::render::effects::SubSpawn], limit: usize) {
        const SUB_SHARE: f32 = 0.85;
        let room = (limit as f32 * SUB_SHARE) as usize;
        for &(child, position, count) in spawns {
            if self.particles.len() >= room {
                break;
            }
            let Some(templates) = self.emitters.get_mut(&child) else {
                continue;
            };
            for template in templates.iter_mut() {
                let available = room.saturating_sub(self.particles.len()) as u32;
                if available == 0 {
                    break;
                }
                let mut emitter = template.clone();
                emitter.position = position;
                emitter.spawn_box = Vec3::ZERO;
                emitter.spawn_radius = 0.0;
                emitter.local_space = None;
                emitter.sub_emitter = None;
                let start = self.particles.len();
                emitter.burst(count.max(1).min(available), &mut self.particles);
                for particle in &mut self.particles[start..] {
                    particle.source = child;
                }
                template.set_seed(emitter.seed());
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct ParticleCurveCache {
    entries: HashMap<u64, (u64, crate::render::effects::ParticleCurves)>,
}

impl ParticleCurveCache {
    pub(crate) fn get(
        &mut self,
        id: u64,
        revision: u64,
        value: &ParticleComponent,
    ) -> crate::render::effects::ParticleCurves {
        use crate::render::effects::ParticleCurves;
        let entry = self.entries.entry(id).or_insert_with(|| {
            (
                revision,
                ParticleCurves::from_components(
                    &value.color_sequence,
                    &value.transparency_sequence,
                    &value.size_sequence,
                ),
            )
        });
        if entry.0 != revision {
            *entry = (
                revision,
                ParticleCurves::from_components(
                    &value.color_sequence,
                    &value.transparency_sequence,
                    &value.size_sequence,
                ),
            );
        }
        entry.1.clone()
    }

    pub(crate) fn retain(&mut self, mut live: impl FnMut(u64) -> bool) {
        self.entries.retain(|id, _| live(*id));
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

impl ParticleSim {
    pub(crate) fn draw(
        &self,
        batcher: &mut ParticleBatcher,
        gfx: &Gfx,
        eye: Vec3,
        view_projection: Mat4,
        dt: f32,
        loaded: &HashSet<u32>,
    ) {
        use crate::render::effects::sample_lifetime;

        let frustum = Frustum::from_view_projection(view_projection);
        let shadow_reach = gfx.shadow_distance();
        batcher.begin();

        for particle in &self.particles {
            let normalized_age = particle.age / particle.lifetime;
            let (life_color, life_alpha, curve_size) = if particle.kind == ParticleKind::Custom {
                let (color, alpha, size) = particle
                    .custom_curves
                    .sample(normalized_age, particle.curve_trajectory);
                (color, alpha, Some(size))
            } else {
                let (color, alpha) = sample_lifetime(particle.kind, normalized_age);
                (color, alpha, None)
            };
            let alpha = particle.alpha * life_alpha;
            if alpha <= 0.0 {
                continue;
            }
            let position = particle
                .local_space
                .and_then(|id| self.anchors.get(&id))
                .map_or(particle.position, |(translation, rotation)| {
                    *translation + *rotation * particle.position
                });
            let depth_position = if particle.z_offset == 0.0 {
                position
            } else {
                position - (eye - position).normalize_or_zero() * particle.z_offset
            };
            let billboard_size = curve_size.map_or(particle.size, glam::Vec2::splat);
            let casts_shadow = self
                .mesh_keys
                .get(&particle.source)
                .is_some_and(|&(mesh, shadow)| shadow && batcher.has_mesh(mesh));
            let shadow = casts_shadow.then_some((position, eye, shadow_reach));
            if !particle_drawn(frustum, depth_position, billboard_size, shadow) {
                continue;
            }
            let mut color = particle.color * life_color;
            let blend = particle.kind.blend();
            let premultiplied_crazy = matches!(blend, BlendMode::PremultipliedAlpha);
            if premultiplied_crazy {
                color /= 0.15;
            }
            let velocity = particle
                .local_space
                .and_then(|id| self.anchors.get(&id))
                .map_or(particle.velocity, |(_, rotation)| {
                    *rotation * particle.velocity
                });
            if let Some(&(mesh, shadow)) = self.mesh_keys.get(&particle.source)
                && batcher.has_mesh(mesh)
            {
                let texture = if particle.custom_texture_key != 0
                    && loaded.contains(&particle.custom_texture_key)
                {
                    particle.custom_texture_key
                } else {
                    MESH_PARTICLE_WHITE
                };
                batcher.push_mesh(
                    texture,
                    mesh,
                    shadow,
                    StaticInstance::mesh_particle(
                        mesh_particle_model(
                            position,
                            velocity,
                            billboard_size.x,
                            particle.rotation,
                        ),
                        [color.x, color.y, color.z, 1.0],
                    ),
                );
                continue;
            }
            let model = oriented_billboard_model(
                eye,
                depth_position,
                billboard_size,
                particle.rotation,
                particle.sprite_orientation,
                velocity,
            );
            let texture = if particle.kind == ParticleKind::Custom
                && particle.custom_texture_key != 0
                && loaded.contains(&particle.custom_texture_key)
            {
                particle.custom_texture_key
            } else {
                builtin_particle_texture_key(particle.kind.texture().index())
            };
            let frame = particle.flipbook.frame(
                particle.flipbook_rate,
                particle.flipbook_phase,
                particle.age,
                normalized_age,
            );
            batcher.push(
                texture,
                blend,
                StaticInstance::particle(
                    model,
                    [color.x, color.y, color.z, alpha],
                    if premultiplied_crazy { 4 } else { 5 },
                    depth_position.distance_squared(eye),
                    velocity * dt,
                )
                .with_flipbook_frame(frame, particle.flipbook.grid()),
            );
        }

        batcher.upload(gfx);
    }
}

pub(crate) fn mesh_particle_model(
    position: Vec3,
    velocity: Vec3,
    size: f32,
    rotation: f32,
) -> Mat4 {
    let axis = velocity.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
    Mat4::from_scale_rotation_translation(
        Vec3::splat(size.max(0.0)),
        Quat::from_axis_angle(axis, rotation),
        position,
    )
}

fn particle_in_view(frustum: Frustum, center: Vec3, size: glam::Vec2) -> bool {
    frustum.intersects(BoundingSphere {
        center,
        radius: size.max(glam::Vec2::splat(0.02)).length() * 0.5,
    })
}

fn particle_drawn(
    frustum: Frustum,
    center: Vec3,
    size: glam::Vec2,
    shadow: Option<(Vec3, Vec3, f32)>,
) -> bool {
    let shadow_kept = shadow
        .is_some_and(|(position, eye, reach)| position.distance_squared(eye) <= reach * reach);
    shadow_kept || particle_in_view(frustum, center, size)
}

fn builtin_particle_texture_key(index: usize) -> u32 {
    1 + index as u32
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ParticleExtra {
    pub(crate) preset: u8,
    pub(crate) style: GpuEmitterStyle,
    pub(crate) rotation: Quat,
    pub(crate) emit_request: u32,
    pub(crate) clear_request: u32,
    pub(crate) burst: u32,
    pub(crate) clear: bool,
    pub(crate) seed: u32,
    pub(crate) surface_part: Option<u64>,
}

impl ParticleExtra {
    pub(crate) fn flipbook(&self) -> Flipbook {
        Flipbook {
            layout: self.style.flipbook_layout,
            mode: self.style.flipbook_mode,
            framerate: glam::Vec2::from_array(self.style.flipbook_framerate),
            start_random: self.style.flipbook_start_random,
        }
    }

    pub(crate) fn new(
        value: &ParticleComponent,
        source: &str,
        preset: u8,
        rotation: Quat,
        parent: Option<u64>,
    ) -> Self {
        let operator = if source.is_empty() {
            0
        } else {
            render::particle_operator_index(source).unwrap_or(0)
        };
        let mut operator_params = [[0.0; 4]; 4];
        for (slot, value) in operator_params.iter_mut().zip(&value.operator_params) {
            *slot = *value;
        }
        Self {
            preset,
            style: GpuEmitterStyle {
                collision_mode: value.collision_mode,
                bounciness: value.bounciness,
                collision_friction: value.collision_friction,
                orientation: value.orientation,
                flipbook_layout: value.flipbook_layout,
                flipbook_mode: value.flipbook_mode,
                flipbook_framerate: [
                    value
                        .flipbook_framerate
                        .min
                        .min(value.flipbook_framerate.max),
                    value
                        .flipbook_framerate
                        .min
                        .max(value.flipbook_framerate.max),
                ],
                flipbook_start_random: value.flipbook_start_random,
                light_influence: value.light_influence,
                light_emission: value.light_emission,
                brightness: value.brightness,
                volumetric_emission: value.volumetric_emission,
                sub_emitter: value
                    .sub_emitter
                    .map(|instance| GpuEmitterKey { instance, part: 0 }),
                sub_on_collision: value.sub_emitter_trigger == 1,
                sub_count: value.sub_emitter_count,
                inherited_by_children: value.velocity_inheritance,
                world_collision: value.world_collision,
                operator,
                operator_params,
            },
            rotation,
            emit_request: value.emit_request,
            clear_request: value.clear_request,
            burst: 0,
            clear: false,
            seed: value.seed,
            surface_part: parent.filter(|_| value.emit_from_surface),
        }
    }
}

pub(crate) fn surface_points(part: &Geometry) -> Vec<[f32; 8]> {
    let mesh = geometry::mesh_of(part);
    let baked = mesh.bake();
    let triangles: Vec<[Vec3; 3]> = baked
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|triangle| {
            let corner =
                |at: usize| Vec3::from_array(baked.vertices[triangle[at] as usize].position);
            [corner(0), corner(1), corner(2)]
        })
        .collect();
    let mut total = 0.0;
    let cumulative: Vec<f32> = triangles
        .iter()
        .map(|[a, b, c]| {
            total += (*b - *a).cross(*c - *a).length() * 0.5;
            total
        })
        .collect();
    if total <= 0.0 {
        return Vec::new();
    }
    let seed = part.collision_key();
    let mut state = (seed as u32 ^ (seed >> 32) as u32) | 1;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    };
    (0..PARTICLE_SURFACE_POINTS)
        .map(|_| {
            let at = random() * total;
            let index = cumulative
                .partition_point(|sum| *sum < at)
                .min(triangles.len() - 1);
            let [a, b, c] = triangles[index];
            let (u, v) = (random().sqrt(), random());
            let point = a * (1.0 - u) + b * (u * (1.0 - v)) + c * (u * v);
            let normal = (b - a).cross(c - a).normalize_or(Vec3::Y);
            [
                point.x, point.y, point.z, 0.0, normal.x, normal.y, normal.z, 0.0,
            ]
        })
        .collect()
}

pub(crate) fn curve_points(curve: &asterune_game_core::instance::object::Curve) -> Vec<[f32; 8]> {
    let table = curve.table();
    let length = table.length();
    if curve.shape().points.len() < 2 || length <= 0.0 {
        return Vec::new();
    }
    let count = PARTICLE_SURFACE_POINTS;
    (0..count)
        .filter_map(|index| table.sample(length * (index as f32 + 0.5) / count as f32))
        .map(|sample| {
            let (point, normal) = (sample.position, sample.normal);
            [
                point.x, point.y, point.z, 0.0, normal.x, normal.y, normal.z, 0.0,
            ]
        })
        .collect()
}

pub(crate) fn particle_colliders(
    world: &World,
    reaches: &[(Vec3, f32)],
) -> Vec<GpuParticleCollider> {
    let scene = world.physics_scene();
    let mut near: Vec<(f32, GpuParticleCollider)> = scene
        .colliders()
        .filter(|collider| collider.solid)
        .filter_map(|collider| {
            let size = collider.shape.size;
            let at = collider.world;
            let radius = size.length() * 0.5;
            let distance = reaches
                .iter()
                .filter_map(|(position, reach)| {
                    let gap = at.position.distance(*position) - radius;
                    (gap <= *reach).then_some(gap)
                })
                .reduce(f32::min)?;
            let ball = collider.shape.shape == Shape::Ball && collider.shape.exact.is_none();
            Some((
                distance,
                GpuParticleCollider::new(at.position, at.rotation, size, ball),
            ))
        })
        .collect();
    drop(scene);
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.into_iter()
        .take(MAX_PARTICLE_COLLIDERS)
        .map(|(_, collider)| collider)
        .collect()
}

#[derive(Clone, Copy)]
pub(crate) struct ParticleAnchor {
    pub(crate) position: Vec3,
    pub(crate) rotation: Quat,
    pub(crate) size: Vec3,
    pub(crate) velocity: Vec3,
    pub(crate) rot_velocity: Vec3,
}

pub(crate) fn particle_anchor(world: &World, parent: Option<u64>) -> Option<ParticleAnchor> {
    let parent = parent?;
    let object = world.world_object(parent)?;
    let motion = world.collider_motion(parent)?;
    Some(ParticleAnchor {
        position: motion.pose.position,
        rotation: motion.pose.rotation,
        size: object.size(),
        velocity: motion.linear,
        rot_velocity: motion.angular,
    })
}

pub(crate) fn particle_attractors(world: &World) -> Vec<GpuAttractor> {
    use asterune_game_core::instance::object::ComponentKind;
    let arena = world.instances();
    arena
        .builtin_ids(ComponentKind::ParticleAttractor)
        .iter()
        .filter_map(|id| {
            let attractor = world.world_object(*id)?.particle_attractor()?;
            if !attractor.enabled || attractor.strength == 0.0 {
                return None;
            }
            Some(GpuAttractor::new(attractor, &arena.region(*id)?))
        })
        .collect()
}

pub(crate) fn particle_limit() -> usize {
    use std::sync::OnceLock;
    static OVERRIDE: OnceLock<Option<usize>> = OnceLock::new();
    OVERRIDE
        .get_or_init(|| {
            asterune_env::PARTICLE_LIMIT
                .parse::<usize>()
                .filter(|value| *value > 0)
        })
        .unwrap_or_else(|| settings::current().profile().particle_limit)
}

#[cfg(test)]
pub(crate) fn billboard_model(eye: Vec3, position: Vec3, size: glam::Vec2, rotation: f32) -> Mat4 {
    oriented_billboard_model(eye, position, size, rotation, 0, Vec3::ZERO)
}

pub(crate) fn oriented_billboard_model(
    eye: Vec3,
    position: Vec3,
    size: glam::Vec2,
    rotation: f32,
    orientation: u8,
    velocity: Vec3,
) -> Mat4 {
    let mut forward = eye - position;
    if forward.length_squared() < 1e-8 {
        forward = Vec3::Z;
    }
    let forward = forward.normalize();
    let along = velocity.try_normalize().unwrap_or(Vec3::Y);
    let (right, up) = match orientation {
        1 => {
            let flat = Vec3::new(forward.x, 0.0, forward.z)
                .try_normalize()
                .unwrap_or(Vec3::Z);
            (Vec3::Y.cross(flat).normalize(), Vec3::Y)
        }
        2 => {
            let side = along.cross(forward);
            let side = if side.length_squared() < 1e-8 {
                along.cross(Vec3::X)
            } else {
                side
            };
            (side.normalize(), along)
        }
        3 => {
            let side = along.cross(Vec3::Y);
            let side = if side.length_squared() < 1e-8 {
                along.cross(Vec3::X)
            } else {
                side
            };
            let right = side.normalize();
            (right, right.cross(along).normalize())
        }
        _ => {
            let mut right = Vec3::Y.cross(forward);
            if right.length_squared() < 1e-8 {
                right = Vec3::X;
            }
            let right = right.normalize();
            (right, forward.cross(right))
        }
    };
    let forward = if orientation == 0 {
        forward
    } else {
        right.cross(up).normalize_or_zero()
    };
    let (sin, cos) = rotation.sin_cos();
    let rolled_right = right * cos + up * sin;
    let rolled_up = up * cos - right * sin;
    let s = size.max(glam::Vec2::splat(0.02));
    Mat4::from_cols(
        (rolled_right * s.x).extend(0.0),
        (rolled_up * s.y).extend(0.0),
        forward.extend(0.0),
        position.extend(1.0),
    )
}

fn normal_id_axis(value: u8) -> Vec3 {
    match value {
        0 => Vec3::X,
        1 => Vec3::Y,
        2 => Vec3::Z,
        3 => -Vec3::X,
        4 => -Vec3::Y,
        5 => -Vec3::Z,
        _ => Vec3::Y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::BUILTIN_PARTICLE_TEXTURE_KEYS;

    #[test]
    fn sprite_orientation_matches_gpu() {
        let size = glam::Vec2::new(0.1, 0.8);
        let eye = Vec3::new(5.0, 3.0, 0.0);
        let velocity = Vec3::new(4.0, -12.0, 0.0);
        let along = oriented_billboard_model(eye, Vec3::ZERO, size, 0.0, 2, velocity);
        let up = along.y_axis.truncate();
        assert!((up.normalize() - velocity.normalize()).length() < 1e-4);
        assert!((up.length() - size.y).abs() < 1e-4);
        assert!(
            along.x_axis.truncate().dot(velocity).abs() < 1e-4,
            "its width lies across it"
        );
        let upright = oriented_billboard_model(eye, Vec3::ZERO, size, 0.0, 1, velocity);
        assert!((upright.y_axis.truncate().normalize() - Vec3::Y).length() < 1e-4);
        assert_eq!(
            oriented_billboard_model(eye, Vec3::ZERO, size, 0.3, 0, velocity),
            billboard_model(eye, Vec3::ZERO, size, 0.3)
        );
    }

    #[test]
    fn mesh_particle_tumbles_across_travel() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        let model = mesh_particle_model(
            at,
            Vec3::new(5.0, 0.0, 0.0),
            2.0,
            std::f32::consts::FRAC_PI_2,
        );
        let tip = model.transform_point3(Vec3::X);
        assert!(tip.distance(at + Vec3::new(0.0, 2.0, 0.0)) < 1e-5, "{tip}");
        let still = mesh_particle_model(at, Vec3::ZERO, 1.0, 0.0);
        assert_eq!(still.transform_point3(Vec3::ONE), at + Vec3::ONE);
    }

    #[test]
    fn curve_cache_tracks_edits_removal_and_reused_ids() {
        use crate::render::effects::NumberSequenceCurve;
        let mut cache = ParticleCurveCache::default();
        let mut value =
            ParticleComponent::for_class(asterune_game_core::instance::ClassId::ParticleEmitter)
                .unwrap();
        let first = cache.get(7, 10, &value);
        assert_eq!(cache.get(7, 10, &value), first);
        for key in &mut value.size_sequence {
            key.value = 9.0;
        }
        let updated = cache.get(7, 11, &value);
        assert_ne!(updated, first);
        assert_eq!(updated.size, NumberSequenceCurve::constant(9.0));
        cache.retain(|_| false);
        assert_eq!(
            cache.get(
                7,
                10,
                &ParticleComponent::for_class(
                    asterune_game_core::instance::ClassId::ParticleEmitter
                )
                .unwrap()
            ),
            first
        );
        cache.clear();
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn curve_points_lie_along_curve() {
        let curve = asterune_game_core::instance::object::Curve::through([
            Vec3::ZERO,
            Vec3::new(10.0, 0.0, 0.0),
        ]);
        let points = curve_points(&curve);
        assert_eq!(points.len(), PARTICLE_SURFACE_POINTS);
        assert!(
            points
                .iter()
                .all(|point| point[1].abs() < 1e-4 && point[2].abs() < 1e-4)
        );
        let xs: Vec<f32> = points.iter().map(|point| point[0]).collect();
        assert!(
            xs[0] < 0.1 && xs[xs.len() - 1] > 9.9,
            "end to end: {} .. {}",
            xs[0],
            xs[xs.len() - 1]
        );
        assert!(
            points.iter().all(|point| (point[5] - 1.0).abs() < 1e-4),
            "facing the curve's up"
        );
    }

    #[test]
    fn particle_culling_edge_sprites() {
        let projection = glam::camera::rh::proj::directx::perspective(
            std::f32::consts::FRAC_PI_2,
            1.0,
            0.1,
            100.0,
        );
        let front = crate::render::Frustum::from_view_projection(projection);
        let size = glam::Vec2::splat(2.0);
        assert!(particle_in_view(front, Vec3::new(0.0, 0.0, -10.0), size));
        assert!(!particle_in_view(front, Vec3::new(0.0, 0.0, 10.0), size));
        assert!(!particle_in_view(front, Vec3::new(20.0, 0.0, -10.0), size));
        assert!(particle_in_view(front, Vec3::new(11.0, 0.0, -10.0), size));
        let turned = crate::render::Frustum::from_view_projection(
            projection * glam::camera::rh::view::look_at_mat4(Vec3::ZERO, Vec3::Z, Vec3::Y),
        );
        assert!(particle_in_view(turned, Vec3::new(0.0, 0.0, 10.0), size));
    }

    #[test]
    fn shadow_casting_particle_kept_outside_view() {
        let projection = glam::camera::rh::proj::directx::perspective(
            std::f32::consts::FRAC_PI_2,
            1.0,
            0.1,
            100.0,
        );
        let front = crate::render::Frustum::from_view_projection(projection);
        let size = glam::Vec2::splat(0.5);
        let behind = Vec3::new(0.0, 0.0, 10.0);
        let caster = |at: Vec3| Some((at, Vec3::ZERO, 40.0));
        assert!(!particle_drawn(front, behind, size, None));
        assert!(particle_drawn(front, behind, size, caster(behind)));
        let beyond = Vec3::new(0.0, 0.0, 60.0);
        assert!(
            !particle_drawn(front, beyond, size, caster(beyond)),
            "past the shadows' reach"
        );
        assert!(particle_drawn(
            front,
            Vec3::new(0.0, 0.0, -10.0),
            size,
            None
        ));
    }

    #[test]
    fn culling_sphere_contains_billboard_corners() {
        for size in [
            glam::Vec2::ZERO,
            glam::Vec2::new(2.0, 0.2),
            glam::Vec2::new(40.0, 7.0),
        ] {
            let radius = size.max(glam::Vec2::splat(0.02)).length() * 0.5;
            for center in [Vec3::ZERO, Vec3::Y * 10.0, Vec3::new(1.0, 2.0, -8.0)] {
                for roll in [0.0, 0.7, 2.4] {
                    let model = billboard_model(Vec3::ZERO, center, size, roll);
                    for x in [-0.5, 0.5] {
                        for y in [-0.5, 0.5] {
                            let corner = model.transform_point3(Vec3::new(x, y, 0.0));
                            assert!(corner.distance(center) <= radius + 1e-5);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn billboard_roll_rotates_basis() {
        let unrotated = billboard_model(Vec3::Z * 10.0, Vec3::ZERO, glam::Vec2::splat(2.0), 0.0);
        let quarter = billboard_model(
            Vec3::Z * 10.0,
            Vec3::ZERO,
            glam::Vec2::splat(2.0),
            std::f32::consts::FRAC_PI_2,
        );
        assert!(unrotated.x_axis.truncate().abs_diff_eq(Vec3::X * 2.0, 1e-5));
        assert!(quarter.x_axis.truncate().abs_diff_eq(Vec3::Y * 2.0, 1e-5));
        assert!(quarter.y_axis.truncate().abs_diff_eq(-Vec3::X * 2.0, 1e-5));
    }

    #[test]
    fn particle_texture_keys_are_stable_and_unique() {
        let mut ids = ParticleTextureIds::default();
        assert_eq!(ids.intern(""), 0);
        assert_eq!(ids.intern("   "), 0);
        let first = ids.intern("astassetid://123");
        assert!(
            first >= BUILTIN_PARTICLE_TEXTURE_KEYS,
            "above every bundled sheet"
        );
        assert_eq!(first, ids.intern(" astassetid://123 "));
        let second = ids.intern("astassetid://124");
        assert_ne!(first, second);
        assert_eq!(ids.intern("astassetid://123"), first);
        ids.clear();
        assert_eq!(ids.intern("astassetid://124"), first, "numbered afresh");
    }
}
