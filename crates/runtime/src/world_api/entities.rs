use asterune_entities::{Bundle, Component, Entity, EntityWorld, OwnerId};

use super::{Color, Vec3, WorldEdit, WorldRead};
use crate::entities::{Entities, MeshAsset};
use crate::instance::object::Shape;

pub struct EntitiesMut<'w> {
    host: &'w mut Entities,
}

pub struct EntitiesRef<'w> {
    world: &'w EntityWorld,
}

macro_rules! entity_reads {
    () => {
        pub fn len(&self) -> usize {
            self.world.len()
        }

        pub fn is_empty(&self) -> bool {
            self.world.is_empty()
        }

        pub fn contains(&self, entity: Entity) -> bool {
            self.world.contains(entity)
        }

        pub fn get<C: Component>(&self, entity: Entity) -> Option<C> {
            self.world.get::<C>(entity)
        }

        pub fn has<C: Component>(&self, entity: Entity) -> bool {
            self.world.has::<C>(entity)
        }
    };
}

impl EntitiesRef<'_> {
    entity_reads!();
}

impl<'w> EntitiesMut<'w> {
    pub fn read(&self) -> EntitiesRef<'_> {
        EntitiesRef {
            world: self.host.world(),
        }
    }
}

impl EntitiesMut<'_> {
    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> Entity {
        self.host.world_mut().spawn(bundle)
    }

    pub fn mesh(&mut self, shape: Shape, size: Vec3, color: Color) -> u32 {
        self.mesh_asset(MeshAsset::shape(
            shape,
            asterune_entities::glam::Vec3::new(size.x, size.y, size.z),
            [color.r, color.g, color.b],
        ))
    }

    pub fn mesh_asset(&mut self, asset: MeshAsset) -> u32 {
        self.host.meshes_mut().intern(asset)
    }

    pub fn spawn_batch<B: Bundle, I: IntoIterator<Item = B>>(&mut self, bundles: I) -> Vec<Entity> {
        let mut out = Vec::new();
        self.host
            .world_mut()
            .spawn_batch(OwnerId::NONE, bundles, Some(&mut out));
        out
    }

    pub fn despawn(&mut self, entity: Entity) -> bool {
        self.host.world_mut().despawn(entity)
    }

    pub fn set<C: Component>(&mut self, entity: Entity, value: C) -> bool {
        self.host.world_mut().set(entity, value)
    }

    pub fn insert<C: Component>(&mut self, entity: Entity, value: C) -> bool {
        self.host.world_mut().insert(entity, value)
    }

    pub fn remove<C: Component>(&mut self, entity: Entity) -> bool {
        self.host.world_mut().remove::<C>(entity)
    }
}

impl WorldEdit<'_> {
    pub fn entities(&mut self) -> EntitiesMut<'_> {
        EntitiesMut {
            host: self.world.entities_mut(),
        }
    }

    pub fn entities_ref(&self) -> EntitiesRef<'_> {
        EntitiesRef {
            world: self.world.entities().world(),
        }
    }
}

impl WorldRead<'_> {
    pub fn entities(&self) -> EntitiesRef<'_> {
        EntitiesRef {
            world: self.world.entities().world(),
        }
    }
}
