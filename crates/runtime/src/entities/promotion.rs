use asterune_entities::glam::{Quat, Vec3};
use asterune_entities::{Entity, Region};
use rustc_hash::FxHashMap;

use super::builtin::{Collider, Mesh, Promotable, Transform, Velocity};
use crate::instance::InstanceId;
use crate::world::World;

const PROMOTIONS_PER_FRAME: usize = 8;
const DEMOTIONS_PER_FRAME: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct PromotionTemplate {
    pub model: InstanceId,
    pub within: f32,
    pub beyond: f32,
    pub limit: u32,
}

#[derive(Clone, Copy, Debug)]
struct Promoted {
    instance: InstanceId,
    template: u32,
    mesh: Option<Mesh>,
    velocity: Option<Velocity>,
    collider: Option<Collider>,
    held: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PromotionEvent {
    pub promoted: bool,
    pub entity: Entity,
    pub instance: InstanceId,
}

#[derive(Default)]
pub(crate) struct Promotions {
    templates: Vec<PromotionTemplate>,
    by_entity: FxHashMap<Entity, Promoted>,
    pub(super) by_instance: FxHashMap<InstanceId, Entity>,
    events: Vec<PromotionEvent>,
    candidates: Vec<(f32, Entity, u32)>,
    focus: Vec<Vec3>,
    demote: Vec<(f32, Entity)>,
    follow: Vec<(Entity, Promoted)>,
    skip: Vec<asterune_entities::OwnerId>,
    within: Vec<f32>,
    seen: rustc_hash::FxHashSet<Entity>,
    query: Option<asterune_entities::QueryState>,
}

impl super::Entities {
    pub fn add_template(&mut self, template: PromotionTemplate) -> u32 {
        let promotions = &mut self.promotions;
        if let Some(i) = promotions.templates.iter().position(|t| *t == template) {
            return i as u32 + 1;
        }
        promotions.templates.push(template);
        promotions.templates.len() as u32
    }

    pub fn template(&self, handle: u32) -> Option<&PromotionTemplate> {
        handle
            .checked_sub(1)
            .and_then(|i| self.promotions.templates.get(i as usize))
    }

    pub fn promoted_instance(&self, entity: Entity) -> Option<InstanceId> {
        self.promotions.by_entity.get(&entity).map(|p| p.instance)
    }

    pub fn promoted_entity(&self, instance: InstanceId) -> Option<Entity> {
        self.promotions.by_instance.get(&instance).copied()
    }

    pub fn promoted_count(&self) -> usize {
        self.promotions.by_entity.len()
    }

    pub fn promotion_events(&self) -> &[PromotionEvent] {
        &self.promotions.events
    }
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    let d = a - b;
    (d.x * d.x + d.z * d.z).sqrt()
}

impl World {
    fn promotion_focus(&self, out: &mut Vec<Vec3>) {
        out.clear();
        out.extend(
            self.data_model
                .player_instances()
                .filter_map(|(player, _)| self.player_body_position(player)),
        );
        if let Some(camera) = self.streaming_focus() {
            out.push(camera);
        }
    }

    pub(crate) fn promote_by_distance(&mut self) {
        self.entities.promotions.events.clear();
        if self.entities.promotions.by_entity.is_empty()
            && self.entities.promotions.templates.is_empty()
        {
            return;
        }
        let mut focus = std::mem::take(&mut self.entities.promotions.focus);
        self.promotion_focus(&mut focus);
        self.follow_promoted();
        let mut demote = std::mem::take(&mut self.entities.promotions.demote);
        demote.clear();
        for (&entity, p) in &self.entities.promotions.by_entity {
            if p.held {
                continue;
            }
            let Some(template) = self.entities.template(p.template) else {
                continue;
            };
            let Some(at) = self.entities.world().get::<Transform>(entity) else {
                continue;
            };
            let near = focus
                .iter()
                .map(|f| flat(at.position, *f))
                .fold(f32::MAX, f32::min);
            if near > template.beyond {
                demote.push((near, entity));
            }
        }
        demote.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for &(_, entity) in demote.iter().take(DEMOTIONS_PER_FRAME) {
            self.demote_entity(entity);
        }
        self.entities.promotions.demote = demote;
        if !focus.is_empty() {
            self.promote_nearest(&focus);
        }
        self.entities.promotions.focus = focus;
    }

    fn promote_nearest(&mut self, focus: &[Vec3]) {
        let reach = self
            .entities
            .promotions
            .templates
            .iter()
            .map(|t| t.within)
            .fold(0.0f32, f32::max);
        if reach <= 0.0 {
            return;
        }
        let mut candidates = std::mem::take(&mut self.entities.promotions.candidates);
        candidates.clear();
        let fields = self.entities.fields();
        let entities = &mut self.entities;
        let mut within = std::mem::take(&mut entities.promotions.within);
        within.clear();
        within.extend(entities.promotions.templates.iter().map(|t| t.within));
        let mut skip = std::mem::take(&mut entities.promotions.skip);
        entities.foliage_owners_into(&mut skip);
        let mut query = match entities.promotions.query.take() {
            Some(query) => query,
            None => entities
                .world_mut()
                .query()
                .read::<Transform>()
                .read::<Promotable>()
                .build(),
        };
        for &centre in focus {
            query.set_region(Region::Near {
                centre,
                radius: reach,
            });
            let promoted = &entities.promotions.by_entity;
            query.for_each_chunk_ref(entities.world(), |chunk| {
                if skip.contains(&chunk.owner()) {
                    return;
                }
                let (position, template) = (
                    chunk.read(fields.position),
                    chunk.read(fields.promotable_template),
                );
                for (i, entity) in chunk.entities().iter().enumerate() {
                    if promoted.contains_key(entity) {
                        continue;
                    }
                    let Some(&reach) = template[i]
                        .checked_sub(1)
                        .and_then(|k| within.get(k as usize))
                    else {
                        continue;
                    };
                    let d = flat(position[i], centre);
                    if d < reach {
                        candidates.push((d, *entity, template[i]));
                    }
                }
            });
        }
        entities.promotions.query = Some(query);
        entities.promotions.within = within;
        entities.promotions.skip = skip;
        candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut seen = std::mem::take(&mut entities.promotions.seen);
        seen.clear();
        candidates.retain(|c| seen.insert(c.1));
        self.entities.promotions.seen = seen;
        let mut promoted = 0;
        let mut settled = 0u64;
        for &(d, entity, handle) in &candidates {
            if promoted == PROMOTIONS_PER_FRAME {
                break;
            }
            let bit = 1u64.checked_shl(handle - 1).unwrap_or(0);
            if settled & bit != 0 {
                continue;
            }
            let template = self.entities.promotions.templates[handle as usize - 1].clone();
            let count = self
                .entities
                .promotions
                .by_entity
                .values()
                .filter(|p| p.template == handle)
                .count() as u32;
            if template.limit > 0 && count >= template.limit {
                let band = (template.beyond - template.within).max(0.0);
                let farthest = self
                    .entities
                    .promotions
                    .by_entity
                    .iter()
                    .filter(|(_, p)| p.template == handle && !p.held)
                    .filter_map(|(e, _)| {
                        let at = self.entities.world().get::<Transform>(*e)?;
                        let near = focus
                            .iter()
                            .map(|f| flat(at.position, *f))
                            .fold(f32::MAX, f32::min);
                        Some((near, *e))
                    })
                    .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                match farthest {
                    Some((far, e)) if d + band < far => {
                        self.demote_entity(e);
                    }
                    _ => {
                        settled |= bit;
                        continue;
                    }
                }
            }
            if self.promote_entity(entity, false).is_some() {
                promoted += 1;
            }
        }
        self.entities.promotions.candidates = candidates;
    }

    fn follow_promoted(&mut self) {
        let mut promoted = std::mem::take(&mut self.entities.promotions.follow);
        promoted.clear();
        promoted.extend(
            self.entities
                .promotions
                .by_entity
                .iter()
                .map(|(e, p)| (*e, *p)),
        );
        for &(entity, p) in &promoted {
            if !self.entities.world().contains(entity) {
                self.entities.promotions.by_entity.remove(&entity);
                self.entities.promotions.by_instance.remove(&p.instance);
                let _ = self.instances_mut().destroy(p.instance);
                continue;
            }
            match self
                .instances()
                .world_pose(p.instance)
                .map(<(Vec3, _)>::from)
            {
                Some((position, rotation)) => {
                    let mut transform = self
                        .entities
                        .world()
                        .get::<Transform>(entity)
                        .unwrap_or(Transform::IDENTITY);
                    transform.position = position;
                    transform.rotation = upright(rotation);
                    self.entities.world_mut().set(entity, transform);
                }
                None => {
                    self.demote_entity(entity);
                }
            }
        }
        self.entities.promotions.follow = promoted;
    }

    pub fn promote_entity(&mut self, entity: Entity, held: bool) -> Option<InstanceId> {
        if let Some(p) = self.entities.promotions.by_entity.get_mut(&entity) {
            p.held |= held;
            return Some(p.instance);
        }
        let world = self.entities.world();
        let handle = world.get::<Promotable>(entity)?.template;
        let owner = world.owner_of(entity)?;
        if self.entities.foliage_owners().contains(&owner) {
            return None;
        }
        let template = self.entities.template(handle)?.clone();
        let transform = world.get::<Transform>(entity)?;
        let mesh = world.get::<Mesh>(entity);
        let velocity = world.get::<Velocity>(entity);
        let collider = world.get::<Collider>(entity);
        let model = self.instances_mut().clone_subtree(template.model).ok()?;
        self.instances_mut().pivot_to(
            model,
            crate::instance::object::Pose::new(transform.position, transform.rotation),
        );
        let root = self.world_root_id();
        if !self.set_instance_parent(model, Some(root)) {
            let _ = self.instances_mut().destroy(model);
            return None;
        }
        let movement = std::iter::once(model)
            .chain(self.instances().descendants(model))
            .find(|id| self.movement_in(*id).is_some());
        if let (Some(movement), Some(v)) = (movement, velocity) {
            let going = Vec3::new(v.linear.x, 0.0, v.linear.z);
            if let Some(direction) = going.try_normalize() {
                let speed = going.length();
                let _ = self.instances_mut().edit_builtin(
                    movement,
                    crate::instance::object::ComponentKind::WalkMode,
                    |object| {
                        if let Some(walk) = object.walk_mode_mut() {
                            walk.walk_speed = speed;
                        }
                    },
                );
                if let Some(controller) = self.controller_mut(movement) {
                    controller.input.direction = direction;
                    controller.input.camera_relative = false;
                }
            }
        }
        let world = self.entities.world_mut();
        world.remove::<Mesh>(entity);
        world.remove::<Velocity>(entity);
        world.remove::<Collider>(entity);
        let promotions = &mut self.entities.promotions;
        promotions.by_entity.insert(
            entity,
            Promoted {
                instance: model,
                template: handle,
                mesh,
                velocity,
                collider,
                held,
            },
        );
        promotions.by_instance.insert(model, entity);
        promotions.events.push(PromotionEvent {
            promoted: true,
            entity,
            instance: model,
        });
        Some(model)
    }

    pub fn demote_entity(&mut self, entity: Entity) -> bool {
        let Some(p) = self.entities.promotions.by_entity.remove(&entity) else {
            return false;
        };
        self.entities.promotions.by_instance.remove(&p.instance);
        let walked = std::iter::once(p.instance)
            .chain(self.instances().descendants(p.instance))
            .find_map(|id| self.controller_motion(id).map(|motor| motor.velocity));
        if let Some((position, rotation)) = self
            .instances()
            .world_pose(p.instance)
            .map(<(Vec3, _)>::from)
        {
            let mut transform = self
                .entities
                .world()
                .get::<Transform>(entity)
                .unwrap_or(Transform::IDENTITY);
            transform.position = position;
            transform.rotation = upright(rotation);
            self.entities.world_mut().set(entity, transform);
        }
        let _ = self.instances_mut().destroy(p.instance);
        let world = self.entities.world_mut();
        if world.contains(entity) {
            if let Some(mesh) = p.mesh {
                world.insert(entity, mesh);
            }
            if let Some(collider) = p.collider {
                world.insert(entity, collider);
            }
            if let Some(mut velocity) = p.velocity {
                if let Some(walking) = walked {
                    velocity.linear = Vec3::new(walking.x, velocity.linear.y, walking.z);
                }
                world.insert(entity, velocity);
            }
        }
        self.entities.promotions.events.push(PromotionEvent {
            promoted: false,
            entity,
            instance: p.instance,
        });
        true
    }
}

fn upright(rotation: Quat) -> Quat {
    let forward = rotation * Vec3::NEG_Z;
    let flat = Vec3::new(forward.x, 0.0, forward.z);
    match flat.try_normalize() {
        Some(f) => Quat::from_rotation_y(f32::atan2(-f.x, -f.z)),
        None => Quat::IDENTITY,
    }
}
