use glam::{Vec2, Vec3};

use crate::render::effects::sequence::ParticleCurves;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParticleKind {
    Custom,
    Fire,
    FireSpark,
    Smoke,
    Sparkles,
    ExplosionCore,
    ExplosionChunk,
    ExplosionShockwave,
    ExplosionSmoke,
}

use super::blend::BlendMode;

impl ParticleKind {
    pub fn blend(self) -> BlendMode {
        match self {
            ParticleKind::Fire
            | ParticleKind::FireSpark
            | ParticleKind::Sparkles
            | ParticleKind::ExplosionCore
            | ParticleKind::ExplosionChunk
            | ParticleKind::ExplosionShockwave => BlendMode::Additive,
            ParticleKind::Smoke | ParticleKind::ExplosionSmoke | ParticleKind::Custom => {
                BlendMode::Alpha
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleTexture {
    Explosion,
    Fire,
    Smoke,
    Sparkles,
}

impl ParticleTexture {
    pub fn index(self) -> usize {
        match self {
            ParticleTexture::Explosion => 0,
            ParticleTexture::Fire => 1,
            ParticleTexture::Smoke => 2,
            ParticleTexture::Sparkles => 3,
        }
    }
}

impl ParticleKind {
    pub fn texture(self) -> ParticleTexture {
        match self {
            ParticleKind::Fire | ParticleKind::ExplosionCore | ParticleKind::ExplosionChunk => {
                ParticleTexture::Fire
            }
            ParticleKind::Smoke | ParticleKind::ExplosionSmoke => ParticleTexture::Smoke,
            ParticleKind::Sparkles | ParticleKind::FireSpark | ParticleKind::Custom => {
                ParticleTexture::Sparkles
            }
            ParticleKind::ExplosionShockwave => ParticleTexture::Explosion,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Particle {
    pub position: Vec3,
    pub velocity: Vec3,
    pub color: Vec3,
    /// Coverage, not RGB; Smoke.Opacity must not darken.
    pub alpha: f32,
    pub size: Vec2,
    pub growth: Vec2,
    pub age: f32,
    pub lifetime: f32,
    pub rotation: f32,
    pub spin: f32,
    pub acceleration: Vec3,
    pub dampening: f32,
    pub z_offset: f32,
    pub kind: ParticleKind,
    pub custom_texture_key: u32,
    pub curve_trajectory: f32,
    pub custom_curves: std::sync::Arc<ParticleCurves>,
    pub local_space: Option<u64>,
    pub source: u64,
    pub flipbook: Flipbook,
    pub flipbook_rate: f32,
    pub flipbook_phase: f32,
    pub sprite_orientation: u8,
    pub collision: u8,
    pub bounciness: f32,
    pub collision_friction: f32,
    pub sub_emitter: Option<u64>,
    pub sub_on_collision: bool,
    pub sub_count: u32,
}

pub type SubSpawn = (u64, Vec3, u32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flipbook {
    pub layout: u8,
    pub mode: u8,
    pub framerate: Vec2,
    pub start_random: bool,
}

impl Flipbook {
    pub fn grid(self) -> u32 {
        1 << self.layout.min(3)
    }

    pub fn frame(self, rate: f32, phase: f32, age: f32, t: f32) -> u32 {
        let frames = self.grid() * self.grid();
        if frames <= 1 {
            return 0;
        }
        if rate < 0.0 {
            return ((-1.0 - rate) as u32).min(frames - 1);
        }
        let count = frames as f32;
        match self.mode {
            1 => ((t.clamp(0.0, 1.0) * count) as u32).min(frames - 1),
            2 => {
                let span = count - 1.0;
                let travelled = (age * rate + phase * count).rem_euclid(2.0 * span);
                let place = if travelled > span {
                    2.0 * span - travelled
                } else {
                    travelled
                };
                (place as u32).min(frames - 1)
            }
            _ => ((age * rate + phase * count).floor().max(0.0) as u32) % frames,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Emitter {
    pub kind: ParticleKind,
    pub position: Vec3,
    pub rate: f32,
    pub lifetime: f32,
    pub life: Vec2,
    pub speed: f32,
    pub speed_range: Vec2,
    pub size: f32,
    pub aspect: Vec2,
    pub color: Vec3,
    pub alpha: f32,
    pub enabled: bool,
    pub rise: f32,
    pub growth: Vec2,
    pub spin: Vec2,
    pub rotation: Vec2,
    pub local_force: Vec3,
    pub global_force: Vec3,
    pub dampening: f32,
    pub z_offset: f32,
    pub velocity_inheritance: f32,
    pub custom_texture_key: u32,
    pub parent_velocity: Vec3,
    pub parent_rot_velocity: Vec3,
    pub spread: f32,
    pub direction: Vec3,
    pub spawn_box: Vec3,
    pub spawn_radius: f32,
    pub custom_curves: std::sync::Arc<ParticleCurves>,
    pub local_space: Option<u64>,
    pub orientation: glam::Quat,
    pub flipbook: Flipbook,
    pub sprite_orientation: u8,
    pub collision: u8,
    pub bounciness: f32,
    pub collision_friction: f32,
    pub sub_emitter: Option<u64>,
    pub sub_on_collision: bool,
    pub sub_count: u32,
    carry: f32,
    seed: u32,
}

impl Emitter {
    pub(crate) fn new(kind: ParticleKind, position: Vec3) -> Self {
        Self {
            kind,
            position,
            rate: 20.0,
            lifetime: 2.0,
            life: Vec2::splat(2.0),
            speed: 4.0,
            speed_range: Vec2::splat(4.0),
            size: 1.0,
            aspect: Vec2::ONE,
            color: Vec3::ONE,
            alpha: 1.0,
            enabled: true,
            rise: 0.0,
            growth: Vec2::ZERO,
            spin: Vec2::ZERO,
            rotation: Vec2::new(0.0, std::f32::consts::TAU),
            local_force: Vec3::ZERO,
            global_force: Vec3::ZERO,
            dampening: 0.0,
            z_offset: 0.0,
            velocity_inheritance: 0.0,
            custom_texture_key: 0,
            parent_velocity: Vec3::ZERO,
            parent_rot_velocity: Vec3::ZERO,
            spread: 1.0,
            direction: Vec3::Y,
            spawn_box: Vec3::ZERO,
            spawn_radius: 0.0,
            custom_curves: ParticleCurves::shared_default(),
            local_space: None,
            orientation: glam::Quat::IDENTITY,
            flipbook: Flipbook::default(),
            sprite_orientation: 0,
            collision: 0,
            bounciness: 0.4,
            collision_friction: 0.0,
            sub_emitter: None,
            sub_on_collision: false,
            sub_count: 0,
            carry: 0.0,
            seed: 0x9e37_79b9,
        }
    }
    pub fn inherit_state(&mut self, previous: &Emitter) {
        self.carry = previous.carry;
        self.seed = previous.seed;
        if self.custom_curves == previous.custom_curves {
            self.custom_curves = std::sync::Arc::clone(&previous.custom_curves);
        }
    }
    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }
    pub fn births(&mut self, dt: f32) -> u32 {
        if !self.enabled {
            return 0;
        }
        self.carry += self.rate.max(0.0) * dt.max(0.0);
        let count = self.carry.floor();
        self.carry -= count;
        self.seed = self
            .seed
            .wrapping_mul(0x2545_f491)
            .wrapping_add(count as u32 | 1);
        count as u32
    }

    pub fn seed(&self) -> u32 {
        self.seed
    }

    pub fn set_seed(&mut self, seed: u32) {
        self.seed = seed.max(1);
    }

    pub fn emit(&mut self, dt: f32, output: &mut Vec<Particle>) {
        if !self.enabled {
            return;
        }
        self.carry += self.rate.max(0.0) * dt.max(0.0);
        let count = self.carry.floor() as usize;
        self.carry -= count as f32;
        let spread = self.spread.clamp(0.0, std::f32::consts::PI);
        for _ in 0..count {
            let cos_theta = 1.0 - self.random() * (1.0 - spread.cos());
            let sin_theta = (1.0 - cos_theta * cos_theta).sqrt();
            let azimuth = self.random() * std::f32::consts::TAU;
            let local_direction = Vec3::new(
                sin_theta * azimuth.cos(),
                cos_theta,
                sin_theta * azimuth.sin(),
            );
            let direction = cone_direction(self.orientation * self.direction, local_direction);
            let spawn = if self.spawn_radius > 0.0 {
                let shell = Vec3::new(
                    self.random() * 2.0 - 1.0,
                    self.random() * 2.0 - 1.0,
                    self.random() * 2.0 - 1.0,
                )
                .try_normalize()
                .unwrap_or(Vec3::Y);
                self.position + shell * self.spawn_radius
            } else {
                self.position
                    + self.orientation
                        * Vec3::new(
                            (self.random() * 2.0 - 1.0) * self.spawn_box.x,
                            (self.random() * 2.0 - 1.0) * self.spawn_box.y,
                            (self.random() * 2.0 - 1.0) * self.spawn_box.z,
                        )
            };
            let custom = self.kind == ParticleKind::Custom;
            let speed = if custom {
                self.random_range(self.speed_range)
            } else {
                self.speed
            };
            let lifetime = if custom {
                self.random_range(self.life)
            } else {
                self.lifetime
            };
            let inherited_velocity =
                if custom && self.local_space.is_none() && self.velocity_inheritance != 0.0 {
                    (self.parent_velocity + self.parent_rot_velocity.cross(spawn - self.position))
                        * self.velocity_inheritance
                } else {
                    Vec3::ZERO
                };
            let frames = self.flipbook.grid() * self.flipbook.grid();
            let flipbook_rate = if frames > 1 && self.flipbook.mode == 3 {
                -1.0 - (self.random() * frames as f32).floor()
            } else {
                self.random_range(self.flipbook.framerate)
            };
            let flipbook_phase = if self.flipbook.start_random {
                self.random()
            } else {
                0.0
            };
            output.push(Particle {
                position: spawn,
                velocity: direction * speed + Vec3::Y * self.rise + inherited_velocity,
                color: self.color,
                alpha: self.alpha,
                size: Vec2::new(self.size * self.aspect.x, self.size * self.aspect.y),
                growth: self.growth,
                age: 0.0,
                lifetime: lifetime.max(0.01),
                rotation: self.rotation.x + self.random() * (self.rotation.y - self.rotation.x),
                spin: self.spin.x + self.random() * (self.spin.y - self.spin.x),
                acceleration: self.local_force + self.global_force,
                dampening: self.dampening,
                z_offset: self.z_offset,
                kind: self.kind,
                custom_texture_key: if custom { self.custom_texture_key } else { 0 },
                curve_trajectory: self.random(),
                custom_curves: std::sync::Arc::clone(&self.custom_curves),
                local_space: self.local_space,
                source: 0,
                flipbook: self.flipbook,
                flipbook_rate,
                flipbook_phase,
                sprite_orientation: self.sprite_orientation,
                collision: self.collision,
                bounciness: self.bounciness,
                collision_friction: self.collision_friction,
                sub_emitter: self.sub_emitter,
                sub_on_collision: self.sub_on_collision,
                sub_count: self.sub_count,
            });
        }
    }

    pub fn burst(&mut self, count: u32, output: &mut Vec<Particle>) {
        if count == 0 {
            return;
        }
        let (rate, enabled, carry) = (self.rate, self.enabled, self.carry);
        self.rate = count as f32;
        self.enabled = true;
        self.carry = 0.0;
        self.emit(1.0, output);
        (self.rate, self.enabled, self.carry) = (rate, enabled, carry);
    }

    fn random_range(&mut self, range: Vec2) -> f32 {
        range.x + (range.y - range.x) * self.random()
    }
}

fn cone_direction(axis: Vec3, local_direction: Vec3) -> Vec3 {
    let axis = axis.try_normalize().unwrap_or(Vec3::Y);
    let tangent = if axis.y.abs() < 0.99 {
        axis.cross(Vec3::Y).normalize()
    } else {
        axis.cross(Vec3::X).normalize()
    };
    let bitangent = tangent.cross(axis).normalize();
    (tangent * local_direction.x + axis * local_direction.y + bitangent * local_direction.z)
        .normalize_or_zero()
}

pub fn dying_sub_spawns(particles: &[Particle], dt: f32, spawns: &mut Vec<SubSpawn>) {
    for particle in particles {
        if !particle.sub_on_collision
            && particle.age + dt >= particle.lifetime
            && let Some(child) = particle.sub_emitter
        {
            spawns.push((child, particle.position, particle.sub_count));
        }
    }
}

pub fn update_particles(particles: &mut Vec<Particle>, dt: f32) {
    for particle in particles.iter_mut() {
        particle.age += dt;
        particle.position += particle.velocity * dt;
        particle.size = (particle.size + particle.growth * dt).max(Vec2::ZERO);
        particle.rotation += particle.spin * dt;
        particle.position += particle.acceleration * (0.5 * dt * dt);
        particle.velocity += particle.acceleration * dt;
        particle.velocity *= (-particle.dampening * dt).exp2();
        if matches!(
            particle.kind,
            ParticleKind::Smoke | ParticleKind::ExplosionSmoke
        ) {
            particle.velocity.y += dt * 0.8;
        }
    }
    particles.retain(|particle| particle.age < particle.lifetime);
}

pub fn collide_particles(
    particles: &mut Vec<Particle>,
    colliders: &[crate::render::GpuParticleCollider],
    spawns: &mut Vec<SubSpawn>,
) {
    if colliders.is_empty() {
        return;
    }
    for particle in particles.iter_mut() {
        if particle.collision == 0 || particle.local_space.is_some() {
            continue;
        }
        let radius = (particle.size.max_element() * 0.25).max(0.05);
        let Some((normal, depth)) = colliders
            .iter()
            .filter_map(|collider| collider.contact(particle.position, radius))
            .max_by(|a, b| a.1.total_cmp(&b.1))
        else {
            continue;
        };
        let response = normal.dot(particle.velocity);
        if response >= 0.0 && depth <= 0.0 {
            continue;
        }
        particle.position += normal * depth.max(0.0);
        if particle.sub_on_collision
            && let Some(child) = particle.sub_emitter
        {
            spawns.push((child, particle.position, particle.sub_count));
        }
        match particle.collision {
            2 => particle.age = particle.lifetime,
            3 => {
                particle.velocity = Vec3::ZERO;
                particle.acceleration = Vec3::ZERO;
            }
            _ if response < 0.0 => {
                let bounce = particle.bounciness;
                let mut velocity = particle.velocity - normal * response;
                velocity = velocity.lerp(Vec3::ZERO, particle.collision_friction.clamp(0.0, 1.0));
                let fast_enough = response.abs() >= 2.0 / (bounce + 1.0).clamp(1.0, 2.0);
                if fast_enough {
                    velocity -= normal * response * bounce;
                }
                particle.velocity = velocity;
            }
            _ => {}
        }
    }
    particles.retain(|particle| particle.age < particle.lifetime);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_particle_collisions_match_gpu() {
        let floor = crate::render::GpuParticleCollider::new(
            Vec3::new(0.0, -0.5, 0.0),
            glam::Quat::IDENTITY,
            Vec3::new(10.0, 1.0, 10.0),
            false,
        );
        let falling = |collision: u8| {
            let mut emitter = Emitter::new(ParticleKind::Custom, Vec3::new(0.0, 0.02, 0.0));
            emitter.collision = collision;
            emitter.bounciness = 0.5;
            emitter.speed_range = Vec2::ZERO;
            let mut out = Vec::new();
            emitter.burst(1, &mut out);
            out[0].velocity = Vec3::new(1.0, -8.0, 0.0);
            out
        };
        let mut dying = falling(2);
        collide_particles(&mut dying, &[floor], &mut Vec::new());
        assert!(dying.is_empty(), "Die: gone on touching the floor");

        let mut bouncing = falling(1);
        collide_particles(&mut bouncing, &[floor], &mut Vec::new());
        let bounced = &bouncing[0];
        assert!(
            (bounced.velocity.y - 4.0).abs() < 1e-4,
            "half its fall back up: {}",
            bounced.velocity
        );
        assert!(
            (bounced.velocity.x - 1.0).abs() < 1e-4,
            "no friction, no slowing along it"
        );
        assert!(bounced.position.y >= 0.05 - 1e-4, "pushed out of the floor");

        let mut sticking = falling(3);
        collide_particles(&mut sticking, &[floor], &mut Vec::new());
        assert_eq!(sticking[0].velocity, Vec3::ZERO);

        let mut ignoring = falling(0);
        collide_particles(&mut ignoring, &[floor], &mut Vec::new());
        assert_eq!(ignoring[0].velocity, Vec3::new(1.0, -8.0, 0.0));

        let mut drop = falling(2);
        drop[0].sub_emitter = Some(7);
        drop[0].sub_on_collision = true;
        drop[0].sub_count = 3;
        let mut spawns = Vec::new();
        collide_particles(&mut drop, &[floor], &mut spawns);
        assert_eq!(spawns.len(), 1);
        assert_eq!((spawns[0].0, spawns[0].2), (7, 3));
        let mut fading = falling(0);
        fading[0].sub_emitter = Some(9);
        fading[0].age = fading[0].lifetime - 0.01;
        let mut spawns = Vec::new();
        dying_sub_spawns(&fading, 1.0 / 60.0, &mut spawns);
        assert_eq!(spawns.len(), 1);
        dying_sub_spawns(&fading, 0.001, &mut Vec::new());
    }

    #[test]
    fn particles_emit_fractionally_and_expire() {
        let mut emitter = Emitter::new(ParticleKind::Fire, Vec3::ZERO);
        emitter.rate = 2.0;
        emitter.lifetime = 0.1;
        let mut particles = Vec::new();
        emitter.emit(0.25, &mut particles);
        assert!(particles.is_empty());
        emitter.emit(0.25, &mut particles);
        assert_eq!(particles.len(), 1);
        update_particles(&mut particles, 0.2);
        assert!(particles.is_empty());
    }

    #[test]
    fn particle_blend_modes() {
        assert_eq!(ParticleKind::Fire.blend(), BlendMode::Additive);
        assert_eq!(ParticleKind::FireSpark.blend(), BlendMode::Additive);
        assert_eq!(ParticleKind::Sparkles.blend(), BlendMode::Additive);
        assert_eq!(ParticleKind::ExplosionCore.blend(), BlendMode::Additive);
        assert_eq!(ParticleKind::Smoke.blend(), BlendMode::Alpha);
        assert_eq!(ParticleKind::ExplosionSmoke.blend(), BlendMode::Alpha);
    }
}
