use asterune_game_protocol::{BodyMotion, CompactTransform};
use glam::Vec3;

use crate::instance::InstanceId;
use crate::instance::object::{BodyMode, ComponentKind, KinematicTarget, NetworkOwner, Pose};
use crate::world::model::World;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyState {
    pub id: InstanceId,
    pub owner: NetworkOwner,
    pub world: Pose,
    pub linear: Vec3,
    pub angular: Vec3,
    pub topology: u32,
    pub epoch: u32,
}

impl BodyState {
    pub fn to_motion(&self) -> BodyMotion {
        BodyMotion {
            body: self.id,
            topology: self.topology,
            epoch: self.epoch,
            network_owner: match self.owner {
                NetworkOwner::Server => None,
                NetworkOwner::Player(player) => Some(player),
            },
            transform: CompactTransform::from_parts(
                asterune_game_protocol::Vec3(self.world.position.to_array()),
                asterune_game_protocol::Quat(self.world.rotation.to_array()),
            ),
            velocity: asterune_game_protocol::Vec3(self.linear.to_array()),
            rot_velocity: asterune_game_protocol::Vec3(self.angular.to_array()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionKey {
    pub id: InstanceId,
    pub world: Pose,
    pub linear: Vec3,
    pub angular: Vec3,
    pub epoch: u32,
}

pub fn motion_state(motion: &BodyMotion) -> (Pose, Vec3, Vec3) {
    let (position, rotation) = motion.transform.parts();
    (
        Pose::new(
            Vec3::from_array(position.0),
            glam::Quat::from_array(rotation.0),
        ),
        Vec3::from_array(motion.velocity.0),
        Vec3::from_array(motion.rot_velocity.0),
    )
}

pub fn motion_owner(motion: &BodyMotion) -> NetworkOwner {
    motion
        .network_owner
        .map_or(NetworkOwner::Server, NetworkOwner::Player)
}

impl World {
    pub fn replicated_bodies(&self) -> Vec<BodyState> {
        let scene = self.physics_scene();
        scene
            .bodies()
            .filter(|body| self.world_object(body.id).is_some())
            .map(|body| BodyState {
                id: body.id,
                owner: body.network_owner,
                world: body.world,
                linear: body.linear_velocity,
                angular: body.angular_velocity,
                topology: topology_of(&scene, &body.colliders),
                epoch: self
                    .object(body.id)
                    .and_then(|object| object.body.as_deref())
                    .map_or(0, |body| body.authority_epoch),
            })
            .collect()
    }

    pub fn player_owned_motion(&self) -> Vec<MotionKey> {
        let scene = self.physics_scene();
        let mut keys: Vec<MotionKey> = scene
            .bodies()
            .filter(|body| matches!(body.network_owner, NetworkOwner::Player(_)))
            .filter_map(|body| {
                let object = self.world_object(body.id)?;
                Some(MotionKey {
                    id: body.id,
                    world: body.world,
                    linear: body.linear_velocity,
                    angular: body.angular_velocity,
                    epoch: object
                        .body
                        .as_deref()
                        .map_or(0, |body| body.authority_epoch),
                })
            })
            .collect();
        keys.sort_unstable_by_key(|key| key.id);
        keys
    }

    pub fn body_state(&self, id: InstanceId) -> Option<BodyState> {
        let object = self.world_object(id)?;
        let body = object.body.as_deref()?;
        let scene = self.physics_scene();
        let topology = scene
            .body(id)
            .map_or(0, |desc| topology_of(&scene, &desc.colliders));
        Some(BodyState {
            id,
            owner: body.network_owner,
            world: object.frame,
            linear: body.linear_velocity,
            angular: body.angular_velocity,
            topology,
            epoch: body.authority_epoch,
        })
    }

    pub fn body_topology(&self, id: InstanceId) -> Option<u32> {
        let scene = self.physics_scene();
        scene
            .body(id)
            .map(|desc| topology_of(&scene, &desc.colliders))
    }

    pub fn apply_body_motion(
        &mut self,
        id: InstanceId,
        world: Pose,
        linear: Vec3,
        angular: Vec3,
    ) -> bool {
        if !world.is_finite() || !linear.is_finite() || !angular.is_finite() {
            return false;
        }
        self.instances_mut()
            .set_body_motion(id, world.settled(), linear, angular)
    }

    pub fn set_body_owner(&mut self, id: InstanceId, owner: NetworkOwner) -> bool {
        let current = self
            .object(id)
            .and_then(|object| object.body.as_deref())
            .map(|body| body.network_owner);
        match current {
            None => false,
            Some(now) if now == owner => true,
            Some(_) => self
                .instances_mut()
                .edit_builtin(id, ComponentKind::RigidBody, |object| {
                    if let Some(body) = object.body.as_deref_mut() {
                        body.network_owner = owner;
                    }
                })
                .is_some(),
        }
    }

    pub fn body_epoch(&self, id: InstanceId) -> Option<u32> {
        Some(self.object(id)?.body.as_deref()?.authority_epoch)
    }

    pub fn set_body_epoch(&mut self, id: InstanceId, epoch: u32) {
        if self.body_epoch(id).is_some_and(|known| known != epoch) {
            let _ = self
                .instances_mut()
                .edit_builtin(id, ComponentKind::RigidBody, |object| {
                    if let Some(body) = object.body.as_deref_mut() {
                        body.authority_epoch = epoch;
                    }
                });
        }
    }

    pub fn body_owner(&self, id: InstanceId) -> Option<NetworkOwner> {
        Some(self.object(id)?.body.as_deref()?.network_owner)
    }

    pub fn is_free_body(&self, id: InstanceId) -> bool {
        self.object(id)
            .and_then(|object| object.body.as_deref())
            .is_some_and(|body| {
                body.mode == BodyMode::Dynamic && body.target != KinematicTarget::Rig
            })
    }
}

fn topology_of(scene: &crate::physics::PhysicsScene, colliders: &[InstanceId]) -> u32 {
    hash_words(colliders.iter().flat_map(|id| {
        let resolved = scene.collider(*id).map(|collider| {
            let [x, y, z] = collider.shape.size.to_array().map(f32::to_bits);
            let flags = u32::from(collider.solid)
                | u32::from(collider.sensor) << 1
                | u32::from(collider.massless) << 2;
            [collider.shape.shape as u32, x, y, z, flags].map(u64::from)
        });
        std::iter::once(*id).chain(resolved.into_iter().flatten())
    }))
}

fn hash_words(words: impl Iterator<Item = u64>) -> u32 {
    let hash = words.fold(0xcbf2_9ce4_8422_2325_u64, |hash, word| {
        (hash ^ word).wrapping_mul(0x0100_0000_01b3)
    });
    (hash ^ (hash >> 32)) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Received {
    Applied,
    TookOwnership,
    Waiting,
    Dropped,
}

#[derive(Debug, Default)]
pub struct MotionInbox {
    waiting: std::collections::HashMap<InstanceId, (u64, BodyMotion)>,
    newest_tick: u64,
}

impl MotionInbox {
    pub const MAX_WAIT_TICKS: u64 = 10 * asterune_game_protocol::SERVER_TICK_RATE as u64;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    pub fn forget(&mut self, body: InstanceId) {
        self.waiting.remove(&body);
    }

    pub fn clear(&mut self) {
        self.waiting.clear();
        self.newest_tick = 0;
    }

    pub fn receive(
        &mut self,
        world: &mut World,
        local: NetworkOwner,
        settled: bool,
        tick: u64,
        motion: &BodyMotion,
    ) -> Received {
        self.newest_tick = self.newest_tick.max(tick);
        if world.body_topology(motion.body) != Some(motion.topology) {
            let newer = self
                .waiting
                .get(&motion.body)
                .is_none_or(|(held, _)| *held <= tick);
            if newer {
                self.waiting.insert(motion.body, (tick, *motion));
            }
            return Received::Waiting;
        }
        if self
            .waiting
            .get(&motion.body)
            .is_some_and(|(held, _)| *held <= tick)
        {
            self.waiting.remove(&motion.body);
        }
        let result = apply(world, local, settled, tick, motion);
        if !settled
            && motion_owner(motion) == local
            && world.remote_motion_tick(motion.body) == Some(tick)
            && world.body_epoch(motion.body) == Some(motion.epoch)
        {
            self.waiting.entry(motion.body).or_insert((tick, *motion));
        }
        result
    }

    pub fn retry(
        &mut self,
        world: &mut World,
        local: NetworkOwner,
        settled: bool,
    ) -> Vec<InstanceId> {
        if self.waiting.is_empty() {
            return Vec::new();
        }
        let oldest = self.newest_tick.saturating_sub(Self::MAX_WAIT_TICKS);
        let mut taken = Vec::new();
        for (body, (tick, motion)) in std::mem::take(&mut self.waiting) {
            if tick < oldest {
                continue;
            }
            if self.receive(world, local, settled, tick, &motion) == Received::TookOwnership {
                taken.push(body);
            }
        }
        taken
    }
}

fn apply(
    world: &mut World,
    local: NetworkOwner,
    settled: bool,
    tick: u64,
    motion: &BodyMotion,
) -> Received {
    let owner = motion_owner(motion);
    let owner = if owner == local && !settled {
        NetworkOwner::Server
    } else {
        owner
    };
    let Some(was_owner) = world.body_owner(motion.body) else {
        return Received::Dropped;
    };
    let known = world.body_epoch(motion.body).unwrap_or(0);
    if motion.epoch.wrapping_sub(known) >= 0x8000_0000 {
        return Received::Dropped;
    }
    let (pose, velocity, rot_velocity) = motion_state(motion);
    let pose = pose.settled();
    if let Some(filter) = net_trace()
        && let Some(node) = world.node(motion.body)
        && filter.iter().any(|name| name == node.name.as_str())
    {
        let here = world.body_state(motion.body);
        tracing::info!(
            "[{local:?} clock={:.3}] PHYS tick={tick} {} owner={owner:?} pos={:?} vel={:?} local_pos={:?} local_vel={:?} local_owner={was_owner:?}",
            world.remote_playback(),
            node.name,
            pose.position.to_array(),
            velocity.to_array(),
            here.map(|body| body.world.position.to_array()),
            here.map(|body| body.linear.to_array()),
        );
    }
    if owner == local {
        if was_owner == local && known == motion.epoch {
            return Received::Dropped;
        }
        if world
            .remote_motion_tick(motion.body)
            .is_some_and(|held| held > tick)
        {
            return Received::Dropped;
        }
        world.clear_remote_motion(motion.body);
        world.set_body_owner(motion.body, owner);
        world.set_body_epoch(motion.body, motion.epoch);
        world.apply_body_motion(motion.body, pose, velocity, rot_velocity);
        return Received::TookOwnership;
    }
    if world
        .remote_motion_tick(motion.body)
        .is_some_and(|held| held >= tick)
    {
        return Received::Dropped;
    }
    if was_owner != owner {
        world.set_body_owner(motion.body, owner);
    }
    world.set_body_epoch(motion.body, motion.epoch);
    world.push_remote_motion(
        motion.body,
        tick,
        pose.position,
        pose.rotation,
        velocity,
        rot_velocity,
    );
    Received::Applied
}

fn net_trace() -> Option<&'static [String]> {
    static NAMES: std::sync::OnceLock<Option<Vec<String>>> = std::sync::OnceLock::new();
    NAMES
        .get_or_init(|| {
            let names = asterune_env::NET_TRACE.string()?;
            Some(names.split(',').map(str::to_owned).collect())
        })
        .as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datamodel::RuntimeContext;
    use crate::world_api::Object;

    #[test]
    fn topology_hash_is_pinned() {
        let [x, y, z] = [1.0_f32, 2.0, 3.0].map(|side| u64::from(side.to_bits()));
        let words = [(1 << 40) | 7, 1, x, y, z, 1];
        assert_eq!(hash_words(words.into_iter()), 0xc0b4_6810);
    }

    #[test]
    fn resized_collider_changes_topology() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        let id = world.spawn(Object::block().size(Vec3::ONE));
        let before = world.body_topology(id);
        world
            .set_object_geometry_size(id, Vec3::new(1.0, 2.0, 1.0))
            .unwrap();
        assert!(before.is_some() && world.body_topology(id) != before);
    }

    #[test]
    fn handoff_uses_authoritative_pose_and_velocity() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        let id = world.spawn(Object::block());
        let local = NetworkOwner::Player(7);
        let mut inbox = MotionInbox::new();
        let mut body = world.body_state(id).unwrap();
        body.linear = Vec3::X * 8.0;
        inbox.receive(&mut world, local, true, 10, &body.to_motion());
        body.owner = local;
        body.epoch = 1;
        body.world.position = Vec3::Z * 4.0;
        body.linear = -Vec3::X;
        assert_eq!(
            inbox.receive(&mut world, local, true, 13, &body.to_motion()),
            Received::TookOwnership
        );
        assert_eq!(world.world_pose(id).unwrap().position, Vec3::Z * 4.0);
        assert_eq!(world.body_state(id).unwrap().linear, -Vec3::X);
        assert!(world.remote_motion_track(id).is_none());
    }

    #[test]
    fn early_grant_survives_join_retries() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        let id = world.spawn(Object::block());
        let local = NetworkOwner::Player(7);
        let mut body = world.body_state(id).unwrap();
        body.owner = local;
        body.epoch = 1;
        body.world.position = Vec3::Z * 4.0;
        let mut inbox = MotionInbox::new();
        inbox.receive(&mut world, local, false, 15, &body.to_motion());
        assert!(inbox.retry(&mut world, local, false).is_empty());
        assert_eq!(world.body_owner(id), Some(NetworkOwner::Server));
        assert_eq!(inbox.retry(&mut world, local, true), vec![id]);
        assert_eq!(world.body_owner(id), Some(local));
        assert_eq!(world.world_pose(id).unwrap().position.z, 4.0);
    }

    #[test]
    fn missed_handoff_refreshes_local_epoch() {
        let mut world = World::new_with_context(RuntimeContext::Client);
        let id = world.spawn(Object::block());
        let local = NetworkOwner::Player(7);
        let mut inbox = MotionInbox::new();
        world.set_body_owner(id, local);
        let mut body = world.body_state(id).unwrap();
        body.epoch += 2;
        body.world.position = Vec3::X * 6.0;
        assert_eq!(
            inbox.receive(&mut world, local, true, 40, &body.to_motion()),
            Received::TookOwnership
        );
        assert_eq!(world.body_epoch(id), Some(body.epoch));
        assert_eq!(world.world_pose(id).unwrap().position.x, 6.0);
        body.world.position = Vec3::ZERO;
        assert_eq!(
            inbox.receive(&mut world, local, true, 41, &body.to_motion()),
            Received::Dropped
        );
        assert_eq!(world.world_pose(id).unwrap().position.x, 6.0);
    }
}
