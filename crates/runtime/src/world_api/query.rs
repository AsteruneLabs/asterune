use glam::Vec3;

use super::{Camera, Class, Handle, Instance, WorldEdit, WorldRead};
use crate::world::{World, WorldQueryFilter};

#[derive(Clone, Debug)]
pub struct RaycastParams {
    pub exclude: Vec<Handle<Instance>>,
    pub include: Option<Vec<Handle<Instance>>>,
    pub collision_group: String,
    pub respect_can_collide: bool,
    pub ignore_water: bool,
    pub brute_force_all_slow: bool,
    pub max_results: usize,
}

impl Default for RaycastParams {
    fn default() -> Self {
        Self {
            exclude: Vec::new(),
            include: None,
            collision_group: "Default".to_owned(),
            respect_can_collide: false,
            ignore_water: false,
            brute_force_all_slow: false,
            max_results: 0,
        }
    }
}

impl RaycastParams {
    pub fn excluding<T: Class>(mut self, handle: Handle<T>) -> Self {
        self.exclude.push(handle.upcast());
        self
    }

    pub(crate) fn filter(&self, world: &World) -> WorldQueryFilter {
        let resolve = |handles: &[Handle<Instance>]| -> Vec<crate::instance::InstanceId> {
            handles
                .iter()
                .filter_map(|handle| super::handle::resolve(world, *handle).ok())
                .collect()
        };
        let (filter_type, filter_descendants) = match &self.include {
            Some(include) => (crate::world::QueryFilterType::Include, resolve(include)),
            None => (
                crate::world::QueryFilterType::Exclude,
                resolve(&self.exclude),
            ),
        };
        WorldQueryFilter {
            filter_descendants,
            filter_type,
            ignore_water: self.ignore_water,
            collision_group: self.collision_group.clone(),
            respect_can_collide: self.respect_can_collide,
            bruteforce_all_slow: self.brute_force_all_slow,
            max_results: self.max_results,
        }
    }

    #[doc(hidden)]
    pub fn from_filter(scene: super::SceneId, filter: &WorldQueryFilter) -> Self {
        let handles: Vec<Handle<Instance>> = filter
            .filter_descendants
            .iter()
            .map(|id| Handle::new(scene, *id))
            .collect();
        let (exclude, include) = match filter.filter_type {
            crate::world::QueryFilterType::Include => (Vec::new(), Some(handles)),
            crate::world::QueryFilterType::Exclude => (handles, None),
        };
        Self {
            exclude,
            include,
            collision_group: filter.collision_group.clone(),
            respect_can_collide: filter.respect_can_collide,
            ignore_water: filter.ignore_water,
            brute_force_all_slow: filter.bruteforce_all_slow,
            max_results: filter.max_results,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaycastHit {
    pub instance: Handle<Instance>,
    pub body: Option<Handle<super::Object>>,
    pub position: Vec3,
    pub normal: Vec3,
    pub distance: f32,
    pub material: u8,
}

fn raycast(
    world: &World,
    origin: Vec3,
    direction: Vec3,
    params: &RaycastParams,
) -> Option<RaycastHit> {
    let hit = world.raycast(origin, direction, &params.filter(world))?;
    Some(RaycastHit::of(world, hit))
}

impl RaycastHit {
    pub(crate) fn of(world: &World, hit: crate::world::WorldRaycastHit) -> Self {
        Self {
            instance: Handle::new(world.scene_id(), hit.instance),
            body: hit.body.map(|body| Handle::new(world.scene_id(), body)),
            position: hit.position,
            normal: hit.normal,
            distance: hit.distance,
            material: hit.material,
        }
    }
}

macro_rules! queries {
    () => {
        pub fn raycast(
            &self,
            origin: Vec3,
            direction: Vec3,
            params: &RaycastParams,
        ) -> Option<RaycastHit> {
            raycast(self.world, origin, direction, params)
        }

        pub fn current_camera(&self) -> Option<Handle<Camera>> {
            self.world
                .current_camera()
                .map(|id| Handle::new(self.world.scene_id(), id))
        }

        pub fn game(&self) -> Handle<Instance> {
            Handle::new(self.world.scene_id(), self.world.data_model.root)
        }

        pub fn world_root(&self) -> Handle<Instance> {
            Handle::new(self.world.scene_id(), self.world.world_root_id())
        }

        pub fn unix_time(&self) -> f64 {
            self.world.unix_time()
        }

        pub fn shared(&self) -> Result<Handle<Instance>, super::WorldError> {
            self.required_service(crate::instance::ClassId::Shared)
        }

        pub fn server_storage(&self) -> Result<Handle<Instance>, super::WorldError> {
            self.required_service(crate::instance::ClassId::Server)
        }

        pub fn client_storage(&self) -> Result<Handle<Instance>, super::WorldError> {
            self.required_service(crate::instance::ClassId::Client)
        }

        pub fn required_service(
            &self,
            class: crate::instance::ClassId,
        ) -> Result<Handle<Instance>, super::WorldError> {
            self.world
                .data_model
                .get_service(class)
                .map(|id| Handle::new(self.world.scene_id(), id))
                .ok_or_else(|| super::WorldError::Refused {
                    operation: "service",
                    reason: format!("the place has no {}", class.name()),
                })
        }
    };
}

impl WorldRead<'_> {
    queries!();
}

impl WorldEdit<'_> {
    queries!();
}
