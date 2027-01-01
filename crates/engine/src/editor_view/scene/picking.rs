use super::*;

impl EditorScene {
    pub fn terrain_hit(&self, x: f32, y: f32) -> Option<TerrainHit> {
        let world = self.world.as_ref()?;
        let (origin, direction) = self.camera.screen_ray(x, y)?;
        if let Some((hit, material)) = world.ground().and_then(|ground| {
            let hit = ground.raycast(origin, direction, MAX_CAMERA_DISTANCE)?;
            Some((hit, ground.wire(hit.material)))
        }) {
            return Some(TerrainHit {
                point: hit.point,
                normal: hit.normal,
                distance: hit.distance,
                ground: false,
                material,
            });
        }
        if direction.y.abs() < 1e-4 {
            return None;
        }
        let distance = -origin.y / direction.y;
        (distance > 0.0 && distance < MAX_CAMERA_DISTANCE).then(|| TerrainHit {
            point: origin + direction * distance,
            normal: Vec3::Y,
            material: MATERIAL_AIR,
            distance,
            ground: true,
        })
    }

    pub fn pick(&self, x: f32, y: f32) -> Option<InstanceId> {
        self.marker_at(x, y).or_else(|| {
            let world = self.world.as_ref()?;
            let (id, reach) = match self.raycast(x, y) {
                Some((id, point)) => (id, point.distance(self.camera.eye())),
                None => (None, MAX_CAMERA_DISTANCE),
            };
            id.filter(|id| Some(*id) != world.terrain_id()).or_else(|| {
                let (origin, direction) = self.camera.screen_ray(x, y)?;
                let (water, _) = world.waters().raycast(origin, direction, reach, |_| true)?;
                Some(water)
            })
        })
    }

    pub fn surface_point(&self, x: f32, y: f32) -> Option<Vec3> {
        self.raycast(x, y).map(|(_, point)| point)
    }

    pub(super) fn raycast(&self, x: f32, y: f32) -> Option<(Option<InstanceId>, Vec3)> {
        let hit = self.raycast_excluding(x, y, &HashSet::new())?;
        Some((hit.part, hit.point))
    }

    pub fn raycast_excluding(
        &self,
        x: f32,
        y: f32,
        ignore: &HashSet<InstanceId>,
    ) -> Option<SurfaceHit> {
        let (origin, direction) = self.camera.screen_ray(x, y)?;
        self.raycast_ray(origin, direction, MAX_CAMERA_DISTANCE, ignore)
    }

    pub fn terrain_instance(&self) -> Option<InstanceId> {
        self.world.as_ref()?.terrain_id()
    }

    pub fn raycast_ray(
        &self,
        origin: Vec3,
        direction: Vec3,
        reach: f32,
        ignore: &HashSet<InstanceId>,
    ) -> Option<SurfaceHit> {
        let world = self.world.as_ref()?;
        let mut part = world.find_part_on_ray(origin, direction * reach, ignore);
        let within = part
            .as_ref()
            .map_or(reach, |hit| hit.position.distance(origin));
        if let Some(seen) = self.visual_only_hit(world, origin, direction, within, ignore) {
            part = Some(seen);
        }
        if let Some(id) = world.terrain_id().filter(|id| !ignore.contains(id)) {
            let distance = part
                .as_ref()
                .map_or(reach, |hit| hit.position.distance(origin));
            let hit = world
                .ground()
                .and_then(|ground| ground.raycast(origin, direction, distance));
            if let Some(hit) = hit {
                return Some(SurfaceHit {
                    part: Some(id),
                    point: hit.point,
                    normal: hit.normal,
                });
            }
        }
        let hit = part?;
        Some(SurfaceHit {
            part: hit.object,
            point: hit.position,
            normal: if hit.normal.length_squared() > 1e-8 {
                hit.normal.normalize()
            } else {
                Vec3::Y
            },
        })
    }

    fn visual_only(&self, world: &World) -> Rc<Vec<InstanceId>> {
        use asterune_game_core::instance::object::ComponentKind;
        let topology = world.instances().topology_revision();
        if let Some((at, ids)) = &*self.visual_only.borrow()
            && *at == topology
        {
            return Rc::clone(ids);
        }
        let ids: Rc<Vec<InstanceId>> = Rc::new(
            world
                .instances()
                .builtin_ids(ComponentKind::Renderable)
                .iter()
                .copied()
                .filter(|id| {
                    world.world_object(*id).is_some_and(|object| {
                        object.collider.is_none() && object.geometry.is_some()
                    })
                })
                .collect(),
        );
        *self.visual_only.borrow_mut() = Some((topology, Rc::clone(&ids)));
        ids
    }

    fn visual_only_hit(
        &self,
        world: &World,
        origin: Vec3,
        direction: Vec3,
        reach: f32,
        ignore: &HashSet<InstanceId>,
    ) -> Option<asterune_game_core::world::PrimitiveRayHit> {
        let mut best: Option<(f32, InstanceId, Vec3)> = None;
        for &id in self.visual_only(world).iter() {
            if ignore.contains(&id) {
                continue;
            }
            let Some(object) = world.world_object(id) else {
                continue;
            };
            let (Some(geometry), Some(renderable)) =
                (object.geometry.as_ref(), object.renderable.as_ref())
            else {
                continue;
            };
            if renderable.transparency >= 0.999 {
                continue;
            }
            let Some(pose) = world.world_pose(id) else {
                continue;
            };
            let inverse = pose.inverse();
            let local_origin = inverse.transform_point(origin);
            let local_direction = inverse.rotation * direction;
            let half = geometry.size.abs() * 0.5;
            let Some((distance, axis)) = ray_box(local_origin, local_direction, half) else {
                continue;
            };
            if distance <= reach && best.is_none_or(|(held, ..)| distance < held) {
                best = Some((distance, id, pose.rotation * axis));
            }
        }
        let (distance, id, normal) = best?;
        Some(asterune_game_core::world::PrimitiveRayHit {
            object: Some(id),
            position: origin + direction * distance,
            normal,
            distance,
        })
    }

    pub fn sweep_limit(
        &self,
        centre: Vec3,
        half: Vec3,
        direction: Vec3,
        ignore: &HashSet<InstanceId>,
    ) -> f32 {
        let Some(world) = self.world.as_ref() else {
            return f32::INFINITY;
        };
        let direction = direction.normalize_or_zero();
        if direction.length_squared() < 0.5 {
            return f32::INFINITY;
        }
        let half = half.abs();
        let mut limit = f32::INFINITY;
        for part in world.drawables() {
            if ignore.contains(&part.id) {
                continue;
            }
            if part.renderable.transparency >= 0.999 {
                continue;
            }
            let bounds = part.bounds();
            if let Some(entry) = box_entry(centre, direction, bounds.min - half, bounds.max + half)
            {
                limit = limit.min(entry);
            }
        }
        limit
    }

    pub fn screen_ray(&self, x: f32, y: f32) -> Option<(Vec3, Vec3)> {
        self.camera.screen_ray(x, y)
    }

    pub fn pick_target(&self, x: f32, y: f32, groups: bool) -> Option<InstanceId> {
        if let Some(marker) = self.marker_at(x, y) {
            return Some(marker);
        }
        if let Some(curve) = self.curve_at(x, y) {
            return Some(curve);
        }
        let picked = self.pick(x, y)?;
        if !groups {
            return Some(picked);
        }
        Some(self.group_of(picked))
    }

    pub fn group_of(&self, id: InstanceId) -> InstanceId {
        let Some(world) = self.world.as_ref() else {
            return id;
        };
        let arena = world.instances();
        let mut outermost = id;
        let mut current = arena.get(id).and_then(|node| node.parent);
        for _ in 0..64 {
            let Some(node) = current.and_then(|id| arena.get(id)) else {
                break;
            };
            if node.class == ClassId::Object
                && world
                    .object(node.id)
                    .is_some_and(|object| object.geometry.is_none())
            {
                outermost = node.id;
            }
            current = node.parent;
        }
        outermost
    }

    pub fn pick_mesh_element(&self, id: InstanceId, x: f32, y: f32) -> Option<mesh_edit::MeshHit> {
        let world = self.world.as_ref()?;
        let geometry = world.drawable(id)?.mesh()?;
        let placement = self.mesh_placement(id)?;
        let (origin, direction) = self.camera.screen_ray(x, y)?;
        mesh_edit::ray_hit(geometry.mesh(), placement, origin, direction)
    }

    pub fn pick_entity(
        &self,
        x: f32,
        y: f32,
    ) -> Option<(asterune_game_core::entities::storage::Entity, f32)> {
        let world = self.world.as_ref()?;
        if world.entities().is_empty() || self.marker_at(x, y).is_some() {
            return None;
        }
        let (origin, direction) = self.camera.screen_ray(x, y)?;
        let reach = self
            .raycast_ray(origin, direction, MAX_CAMERA_DISTANCE, &HashSet::new())
            .map_or(MAX_CAMERA_DISTANCE, |hit| hit.point.distance(origin));
        world
            .entities()
            .pick(origin, direction, reach, self.camera.eye())
    }

    pub fn inspect_entity(
        &self,
        entity: asterune_game_core::entities::storage::Entity,
    ) -> Option<asterune_game_core::entities::EntityInspection> {
        self.world.as_ref()?.entities().inspect(entity)
    }

    pub fn entity_report(&self) -> Option<asterune_game_core::entities::EntityWorldReport> {
        let world = self.world.as_ref()?;
        Some(world.entities().report(world.instances()))
    }

    pub fn set_entity_mark(&mut self, mark: Option<(Vec3, Quat, Vec3)>) {
        self.entity_mark = mark;
    }
}

fn ray_box(origin: Vec3, direction: Vec3, half: Vec3) -> Option<(f32, Vec3)> {
    let mut near = f32::NEG_INFINITY;
    let mut far = f32::INFINITY;
    let mut axis = Vec3::Y;
    for index in 0..3 {
        let (o, d, h) = (origin[index], direction[index], half[index]);
        if d.abs() < 1e-9 {
            if o.abs() > h {
                return None;
            }
            continue;
        }
        let (a, b) = ((-h - o) / d, (h - o) / d);
        let (enter, leave) = if a < b { (a, b) } else { (b, a) };
        if enter > near {
            near = enter;
            let mut face = Vec3::ZERO;
            face[index] = -d.signum();
            axis = face;
        }
        far = far.min(leave);
        if near > far {
            return None;
        }
    }
    if far < 0.0 {
        return None;
    }
    Some((near.max(0.0), axis))
}
