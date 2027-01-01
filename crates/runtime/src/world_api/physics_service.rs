use super::WorldError;
use crate::instance::{ClassId, InstanceId};
use crate::world::World;

#[derive(Clone, Copy)]
pub struct PhysicsRef<'w> {
    world: &'w World,
}

fn check(world: &World, id: InstanceId) -> Result<(), WorldError> {
    match world.node(id) {
        Some(node) if node.class == ClassId::Physics => Ok(()),
        Some(node) => Err(WorldError::WrongClass {
            expected: "Physics",
            found: node.class.name(),
            id,
        }),
        None => Err(WorldError::Gone {
            class: "Physics",
            id,
        }),
    }
}

impl<'w> PhysicsRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        check(world, id)?;
        Ok(Self { world })
    }
}

pub struct PhysicsMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> PhysicsMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollisionGroup {
    pub name: String,
    pub id: u32,
}

fn refused(operation: &'static str, reason: String) -> WorldError {
    WorldError::Refused { operation, reason }
}

#[asterune_macros::api(class = "Physics", family = "physics_service.groups", read = PhysicsRef)]
impl PhysicsMut<'_> {
    /// Registers the collision group `name`.
    #[api(method = "CreateCollisionGroup", parallel = "SerialOnly", reflect = method("CreateCollisionGroup"))]
    pub fn create_collision_group(&mut self, name: String) -> Result<(), WorldError> {
        check(self.world, self.id)?;
        self.world
            .collision_groups
            .create_group(name.clone())
            .map_err(|error| refused("CreateCollisionGroup", error.reason(&name)))?;
        self.world.sync_collision_groups();
        Ok(())
    }

    /// Registers the collision group `name` (not empty).
    #[api(method = "RegisterCollisionGroup", parallel = "SerialOnly")]
    pub fn register_collision_group(&mut self, name: String) -> Result<(), WorldError> {
        check(self.world, self.id)?;
        if name.is_empty() {
            return Err(WorldError::Invalid {
                property: "RegisterCollisionGroup",
                reason: "expects a non-empty group name".into(),
            });
        }
        self.world
            .collision_groups
            .create_group(name.clone())
            .map_err(|error| refused("RegisterCollisionGroup", error.reason(&name)))?;
        self.world.sync_collision_groups();
        Ok(())
    }

    /// Unregisters the collision group `name` (not Default).
    #[api(method = "UnregisterCollisionGroup", parallel = "SerialOnly")]
    pub fn unregister_collision_group(&mut self, name: String) -> Result<(), WorldError> {
        check(self.world, self.id)?;
        if !self.world.collision_groups.remove_group(&name) {
            return Err(refused(
                "UnregisterCollisionGroup",
                format!("'{name}' is not a collision group that can be unregistered"),
            ));
        }
        self.world.sync_collision_groups();
        Ok(())
    }

    /// Says whether parts of groups `name1` and `name2` collide.
    #[api(
        method = "CollisionGroupSetCollidable", parallel = "SerialOnly",
        reflect = method("CollisionGroupSetCollidable")
    )]
    pub fn collision_group_set_collidable(
        &mut self,
        name1: String,
        name2: String,
        collidable: bool,
    ) -> Result<(), WorldError> {
        check(self.world, self.id)?;
        let unknown = if self.world.collision_groups.has_group(&name1) {
            name2.clone()
        } else {
            name1.clone()
        };
        self.world
            .collision_groups
            .set_collidable(name1, name2, collidable)
            .map_err(|error| refused("CollisionGroupSetCollidable", error.reason(&unknown)))?;
        self.world.sync_collision_groups();
        Ok(())
    }
}

#[asterune_macros::api(class = "Physics", family = "physics_service.queries", read = PhysicsRef)]
impl PhysicsRef<'_> {
    /// Whether parts of groups `a` and `b` collide.
    #[api(
        method = "CollisionGroupsAreCollidable", parallel = "ReadParallel",
        reflect = method("CollisionGroupsAreCollidable")
    )]
    pub fn collision_groups_are_collidable(
        &self,
        a: String,
        b: String,
    ) -> Result<bool, WorldError> {
        Ok(self.world.collision_groups.are_collidable(&a, &b))
    }

    /// Whether the collision group `name` is registered.
    #[api(method = "IsCollisionGroupRegistered", parallel = "ReadParallel")]
    pub fn is_collision_group_registered(&self, name: String) -> Result<bool, WorldError> {
        Ok(self.world.collision_groups.has_group(&name))
    }

    /// Every registered collision group, in order (`{ name, id }` each).
    #[api(
        method = "GetRegisteredCollisionGroups",
        returns = "table",
        parallel = "ReadParallel"
    )]
    pub fn registered_collision_groups(
        &self,
    ) -> Result<Vec<crate::world_api::CollisionGroup>, WorldError> {
        Ok(self
            .world
            .collision_groups
            .group_names()
            .iter()
            .enumerate()
            .map(|(index, name)| crate::world_api::CollisionGroup {
                name: name.clone(),
                id: index as u32,
            })
            .collect())
    }
}
