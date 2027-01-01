use super::math::Vec3;
use super::{WorldEdit, WorldError, WorldRead};
use crate::world::World;

#[derive(Clone, Copy)]
pub struct WorldSettingsRef<'w> {
    world: &'w World,
}

impl<'w> WorldSettingsRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World) -> Self {
        Self { world }
    }

    pub fn gravity(&self) -> f32 {
        self.world.gravity
    }

    pub fn gravity_direction(&self) -> Vec3 {
        self.world.gravity_direction
    }
}

pub struct WorldSettingsMut<'w> {
    world: &'w mut World,
}

impl<'w> WorldSettingsMut<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w mut World) -> Self {
        Self { world }
    }
}

impl WorldRead<'_> {
    pub fn world_settings(&self) -> WorldSettingsRef<'_> {
        WorldSettingsRef::of(self.world)
    }
}

impl WorldEdit<'_> {
    pub fn world_settings(&self) -> WorldSettingsRef<'_> {
        WorldSettingsRef::of(self.world)
    }

    pub fn world_settings_mut(&mut self) -> WorldSettingsMut<'_> {
        WorldSettingsMut::of(self.world)
    }
}

impl WorldSettingsRef<'_> {
    pub fn streaming_enabled(&self) -> bool {
        self.world.data_model.world_record().streaming_enabled
    }
    pub fn streaming_min_radius(&self) -> f32 {
        self.world.data_model.world_record().streaming_min_radius
    }
    pub fn streaming_target_radius(&self) -> f32 {
        self.world.data_model.world_record().streaming_target_radius
    }
    pub fn global_wind(&self) -> Vec3 {
        Vec3::from_array(self.world.data_model.world_record().global_wind)
    }
    pub fn current_camera(&self) -> Option<crate::world_api::Handle<crate::world_api::Camera>> {
        self.world
            .current_camera()
            .map(|id| crate::world_api::Handle::new(self.world.scene_id(), id))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterSample {
    pub object: crate::world_api::Handle<crate::world_api::Object>,
    pub height: f32,
    pub depth: f32,
    pub velocity: glam::Vec3,
}

#[asterune_macros::api(class = "World", family = "world.environment", read = WorldSettingsRef)]
impl WorldSettingsMut<'_> {
    /// Camera used to render the world.
    #[api(property = "CurrentCamera", get = current_camera)]
    pub fn set_current_camera(
        &mut self,
        camera: Option<crate::world_api::Handle<crate::world_api::Camera>>,
    ) -> Result<(), WorldError> {
        self.world
            .set_current_camera(camera.map(|camera| camera.id()))
            .map_err(|reason| WorldError::Refused {
                operation: "set CurrentCamera",
                reason: reason.to_string(),
            })
    }
}

#[asterune_macros::api(class = "World", family = "world.clock", read = WorldSettingsRef)]
impl WorldSettingsRef<'_> {
    /// Elapsed simulation time in seconds.
    #[api(property = "DistributedGameTime", read_only)]
    pub fn distributed_game_time(&self) -> f64 {
        self.world.clock()
    }
}

#[asterune_macros::api(class = "World", family = "world.ground", read = WorldSettingsRef)]
impl WorldSettingsRef<'_> {
    /// Terrain under the scene root, falling back to the world's terrain.
    #[api(property = "Terrain", read_only)]
    pub fn terrain(&self) -> Option<crate::world_api::Handle<crate::world_api::Terrain>> {
        self.world
            .terrain_id()
            .map(|id| crate::world_api::Handle::new(self.world.scene_id(), id))
    }

    /// Environment from the main scene or the first one in the world. A nil value selects the
    /// engine defaults.
    #[api(property = "Environment", read_only)]
    pub fn environment(&self) -> Option<crate::world_api::Handle<crate::world_api::Instance>> {
        self.world
            .environment_id()
            .map(|id| crate::world_api::Handle::new(self.world.scene_id(), id))
    }
}

#[asterune_macros::api(class = "World", family = "world.queries", read = WorldSettingsRef)]
impl WorldSettingsRef<'_> {
    /// Returns acceleration at `position` in metres per second squared, including local gravity
    /// fields.
    #[api(method = "GetGravityAt", parallel = "ReadParallel")]
    pub fn gravity_at(&self, position: glam::Vec3) -> Result<glam::Vec3, WorldError> {
        if !position.is_finite() {
            return Err(WorldError::Invalid {
                property: "GetGravityAt",
                reason: "expects a finite Vector3".into(),
            });
        }
        Ok(self.world.gravity_at(position))
    }

    /// Returns the water sample at `position` or nil if no water is within `above` metres below
    /// it. Ignores waves. The default tolerance is zero.
    #[api(
        method = "SampleWater",
        args = "position, above",
        arg_types = "Vector3, number?",
        returns = "WaterSample?",
        parallel = "ReadParallel"
    )]
    pub fn sample_water(
        &self,
        position: glam::Vec3,
        above: Option<f32>,
    ) -> Result<Option<crate::world_api::WaterSample>, WorldError> {
        let above = above.unwrap_or(0.0);
        if !position.is_finite() || !above.is_finite() {
            return Err(WorldError::Invalid {
                property: "SampleWater",
                reason: "expects a finite position and number".into(),
            });
        }
        Ok(self
            .world
            .sample_water(position, above.max(0.0))
            .map(|water| WaterSample {
                object: crate::world_api::Handle::new(self.world.scene_id(), water.object),
                height: water.height,
                depth: water.depth,
                velocity: water.velocity,
            }))
    }

    /// Returns the first hit along a ray from `origin`. The magnitude of `direction` sets the
    /// maximum distance.
    #[api(
        method = "Raycast",
        args = "origin, direction, raycastParams",
        arg_types = "Vector3, Vector3, RaycastParams?",
        returns = "RaycastResult?",
        parallel = "ReadParallel"
    )]
    pub fn raycast(
        &self,
        origin: glam::Vec3,
        direction: glam::Vec3,
        params: Option<crate::world_api::RaycastParams>,
    ) -> Result<Option<crate::world_api::RaycastHit>, WorldError> {
        let filter = params.unwrap_or_default().filter(self.world);
        Ok(self
            .world
            .raycast(origin, direction, &filter)
            .map(|hit| crate::world_api::RaycastHit::of(self.world, hit)))
    }

    /// Returns the first hit when sweeping a box of `size` from `transform` along `direction`.
    #[api(
        method = "Blockcast",
        args = "transform, size, direction, params",
        arg_types = "Transform, Vector3, Vector3, RaycastParams?",
        returns = "RaycastResult?",
        parallel = "ReadParallel"
    )]
    pub fn blockcast(
        &self,
        transform: crate::world_api::Transform,
        size: glam::Vec3,
        direction: glam::Vec3,
        params: Option<crate::world_api::RaycastParams>,
    ) -> Result<Option<crate::world_api::RaycastHit>, WorldError> {
        let filter = params.unwrap_or_default().filter(self.world);
        Ok(self
            .world
            .shapecast(
                crate::world::QueryShape::Box(size),
                transform.position,
                transform.rotation,
                direction,
                &filter,
            )
            .map(|hit| crate::world_api::RaycastHit::of(self.world, hit)))
    }

    /// Returns the first hit when sweeping a sphere of `radius` from `position` along
    /// `direction`.
    #[api(
        method = "Spherecast",
        args = "position, radius, direction, params",
        arg_types = "Vector3, number, Vector3, RaycastParams?",
        returns = "RaycastResult?",
        parallel = "ReadParallel"
    )]
    pub fn spherecast(
        &self,
        position: glam::Vec3,
        radius: f32,
        direction: glam::Vec3,
        params: Option<crate::world_api::RaycastParams>,
    ) -> Result<Option<crate::world_api::RaycastHit>, WorldError> {
        let filter = params.unwrap_or_default().filter(self.world);
        Ok(self
            .world
            .shapecast(
                crate::world::QueryShape::Sphere(radius),
                position,
                glam::Quat::IDENTITY,
                direction,
                &filter,
            )
            .map(|hit| crate::world_api::RaycastHit::of(self.world, hit)))
    }

    /// Sweeps the shape of `part` along `direction` and returns the first hit, excluding `part`
    /// itself.
    #[api(
        method = "Shapecast",
        args = "part, direction, params",
        arg_types = "Object, Vector3, RaycastParams?",
        returns = "RaycastResult?",
        parallel = "ReadParallel"
    )]
    pub fn shapecast(
        &self,
        part: crate::world_api::Handle<crate::world_api::Object>,
        direction: glam::Vec3,
        params: Option<crate::world_api::RaycastParams>,
    ) -> Result<Option<crate::world_api::RaycastHit>, WorldError> {
        let id = part.id();
        let mut filter = params.unwrap_or_default().filter(self.world);
        let Some(subject) = self.world.physics_scene().collider(id).cloned() else {
            return Ok(None);
        };
        let shape = crate::world::query_shape_for_part(&subject);
        let (position, rotation) = (subject.world.position, subject.world.rotation);
        if filter.filter_type == crate::world::QueryFilterType::Exclude
            && !filter.filter_descendants.contains(&id)
        {
            filter.filter_descendants.push(id);
        }
        Ok(self
            .world
            .shapecast(shape, position, rotation, direction, &filter)
            .map(|hit| crate::world_api::RaycastHit::of(self.world, hit)))
    }

    /// Returns parts whose bounds intersect the box of `size` at `transform`.
    #[api(
        method = "OverlapBox",
        args = "transform, size, overlapParams",
        arg_types = "Transform, Vector3, OverlapParams?",
        returns = "{ Object }",
        parallel = "ReadParallel"
    )]
    pub fn overlap_box(
        &self,
        transform: crate::world_api::Transform,
        size: glam::Vec3,
        params: Option<crate::world_api::RaycastParams>,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Object>>, WorldError> {
        let filter = params.unwrap_or_default().filter(self.world);
        let scene = self.world.scene_id();
        Ok(self
            .world
            .parts_bounds_in(
                crate::world::QueryShape::Box(size),
                transform.position,
                transform.rotation,
                &filter,
            )
            .into_iter()
            .map(|id| crate::world_api::Handle::new(scene, id))
            .collect())
    }

    /// Returns parts whose bounds intersect the sphere of `radius` at `position`.
    #[api(
        method = "OverlapSphere",
        args = "position, radius, overlapParams",
        arg_types = "Vector3, number, OverlapParams?",
        returns = "{ Object }",
        parallel = "ReadParallel"
    )]
    pub fn overlap_sphere(
        &self,
        position: glam::Vec3,
        radius: f32,
        params: Option<crate::world_api::RaycastParams>,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Object>>, WorldError> {
        let filter = params.unwrap_or_default().filter(self.world);
        let scene = self.world.scene_id();
        Ok(self
            .world
            .parts_bounds_in(
                crate::world::QueryShape::Sphere(radius),
                position,
                glam::Quat::IDENTITY,
                &filter,
            )
            .into_iter()
            .map(|id| crate::world_api::Handle::new(scene, id))
            .collect())
    }

    /// Returns parts overlapping `part`.
    #[api(
        method = "GetObjectsInObject",
        args = "part, overlapParams",
        arg_types = "Object, OverlapParams?",
        returns = "{ Object }",
        parallel = "ReadParallel"
    )]
    pub fn parts_in_part(
        &self,
        part: crate::world_api::Handle<crate::world_api::Object>,
        params: Option<crate::world_api::RaycastParams>,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Object>>, WorldError> {
        let filter = params.unwrap_or_default().filter(self.world);
        let scene = self.world.scene_id();
        Ok(self
            .world
            .parts_in_part(part.id(), &filter)
            .into_iter()
            .map(|id| crate::world_api::Handle::new(scene, id))
            .collect())
    }

    /// Returns true if any part in `parts` touches a part outside the set. The `overlapIgnored`
    /// tolerance defaults to zero metres.
    #[api(
        method = "AreTouchingOthers",
        args = "partList, overlapIgnored",
        arg_types = "{ Object }, number?",
        parallel = "ReadParallel"
    )]
    pub fn are_touching_others(
        &self,
        parts: Vec<crate::world_api::Handle<crate::world_api::Object>>,
        overlap_ignored: Option<f32>,
    ) -> Result<bool, WorldError> {
        let ids: Vec<_> = parts.iter().map(|part| part.id()).collect();
        Ok(self
            .world
            .are_touching_others(&ids, overlap_ignored.unwrap_or(0.0)))
    }
}
