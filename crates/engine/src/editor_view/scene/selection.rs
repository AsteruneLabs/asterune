use super::*;

impl EditorScene {
    pub fn set_selected(&mut self, selected: impl IntoIterator<Item = InstanceId>) {
        self.selected = selected
            .into_iter()
            .filter(|id| {
                self.world
                    .as_ref()
                    .is_some_and(|world| world.node(*id).is_some())
            })
            .collect();
        self.selected_lookup.take();
        self.refresh_members();
    }

    pub(super) fn is_selected(&self, id: InstanceId) -> bool {
        self.selected_lookup
            .get_or_init(|| self.selected.iter().copied().collect())
            .contains(&id)
    }

    pub(super) fn refresh_members(&mut self) {
        self.selected_parts = self
            .selected
            .clone()
            .into_iter()
            .map(|id| self.parts_of(id))
            .collect();
        self.selected_parts_lookup.take();
        self.hovered_parts = match self.hovered {
            Some(id) => self.parts_of(id),
            None => Vec::new(),
        };
    }

    pub fn selected(&self) -> &[InstanceId] {
        &self.selected
    }

    pub fn primary(&self) -> Option<InstanceId> {
        self.selected.first().copied()
    }

    pub fn parts_of(&self, id: InstanceId) -> Vec<InstanceId> {
        let Some(world) = self.world.as_ref() else {
            return Vec::new();
        };
        std::iter::once(id)
            .chain(world.instances().descendants(id))
            .filter(|child| world.object_box(*child).is_some())
            .collect()
    }

    pub fn selection_parts(&self) -> Vec<InstanceId> {
        if let [members] = self.selected_parts.as_slice() {
            return members.clone();
        }
        let mut parts = Vec::new();
        let mut seen = HashSet::new();
        for members in &self.selected_parts {
            for part in members {
                if seen.insert(*part) {
                    parts.push(*part);
                }
            }
        }
        parts
    }

    pub(super) fn primary_parts(&self) -> &[InstanceId] {
        self.selected_parts.first().map_or(&[], Vec::as_slice)
    }

    pub fn parts_bounds(&self) -> Option<[Vec3; 2]> {
        self.bounds_of(&self.selection_parts())
    }

    pub fn selection_bounds(&self) -> Option<[Vec3; 2]> {
        let mut parts = self.selection_parts();
        for id in &self.selected {
            if !parts.contains(id) {
                parts.push(*id);
            }
        }
        self.bounds_of(&parts)
    }

    pub(super) fn bounds_of(&self, parts: &[InstanceId]) -> Option<[Vec3; 2]> {
        let world = self.world.as_ref()?;
        let mut minimum = Vec3::splat(f32::INFINITY);
        let mut maximum = Vec3::splat(f32::NEG_INFINITY);
        for id in parts {
            let Some(bounds) = world.object_aabb(*id) else {
                continue;
            };
            minimum = minimum.min(bounds.min);
            maximum = maximum.max(bounds.max);
        }
        (minimum.is_finite() && maximum.is_finite()).then_some([minimum, maximum])
    }

    pub fn primary_anchor(&self) -> Option<Vec3> {
        let world = self.world.as_ref()?;
        let primary = self.primary()?;
        if let Some((pose, _)) = world.object_box(primary) {
            return Some(pose.position);
        }
        if let Some(placed) = self.primary_placement() {
            return Some(placed.position);
        }
        let [minimum, maximum] = self.bounds_of(self.primary_parts())?;
        Some((minimum + maximum) * 0.5)
    }

    pub fn selected_screen_position(&self) -> Option<[f32; 2]> {
        self.world_to_screen(self.primary_anchor()?)
    }

    fn gizmo_size(&self, id: InstanceId, size: Vec3) -> Vec3 {
        use asterune_game_core::instance::object::ComponentKind;
        if !self
            .component_focus
            .contains(&(id, ComponentKind::Collider))
        {
            return size;
        }
        self.world
            .as_ref()
            .and_then(|world| world.object(id))
            .and_then(|object| object.collider_size())
            .unwrap_or(size)
    }

    pub fn selected_transform(&self) -> Option<crate::editor_view::gizmo::EditorTransform> {
        let world = self.world.as_ref()?;
        let primary = self.primary()?;
        if let Some((pose, size)) = world.object_box(primary) {
            return Some(crate::editor_view::gizmo::EditorTransform::new(
                pose.position,
                pose.rotation,
                self.gizmo_size(primary, size),
            ));
        }
        if let Some(placed) = self.primary_placement() {
            return Some(crate::editor_view::gizmo::EditorTransform::new(
                placed.position,
                placed.rotation,
                placed.size.unwrap_or(Vec3::ONE),
            ));
        }
        let [minimum, maximum] = self.bounds_of(self.primary_parts())?;
        Some(crate::editor_view::gizmo::EditorTransform::new(
            (minimum + maximum) * 0.5,
            glam::Quat::IDENTITY,
            maximum - minimum,
        ))
    }

    pub(super) fn primary_placement(&self) -> Option<Placement> {
        use asterune_game_core::instance::placement;
        let world = self.world.as_ref()?;
        let primary = self.primary()?;
        let arena = world.instances();
        placement::world_placement(arena, placement::placement_target(arena, primary)?)
    }

    pub fn is_part(&self, id: InstanceId) -> bool {
        self.world.as_ref().is_some_and(|world| {
            world.object_box(id).is_some()
                && world
                    .object(id)
                    .is_some_and(|object| object.collider.is_some() || object.renderable.is_some())
        })
    }

    pub fn is_terrain_stamp(&self, id: InstanceId) -> bool {
        let object = self.world.as_ref().and_then(|world| world.object(id));
        object.is_some_and(|object| object.geometry.is_none() && object.terrain_stamp().is_some())
    }

    pub fn part_transform(
        &self,
        id: InstanceId,
    ) -> Option<crate::editor_view::gizmo::EditorTransform> {
        let (pose, size) = self.world.as_ref()?.object_box(id)?;
        Some(crate::editor_view::gizmo::EditorTransform::new(
            pose.position,
            pose.rotation,
            self.gizmo_size(id, size),
        ))
    }

    pub fn selected_screen_bounds(&self) -> Option<[[f32; 2]; 2]> {
        if self.primary().is_some_and(|id| !self.is_part(id))
            && let Some(placed) = self.primary_placement()
            && let Some(size) = placed.size
        {
            return self.box_screen_bounds(placed.position, placed.rotation, size);
        }
        let parts = self.primary_parts().to_vec();
        let mut minimum = [f32::INFINITY; 2];
        let mut maximum = [f32::NEG_INFINITY; 2];
        for part in parts {
            let Some([low, high]) = self.part_screen_bounds(part) else {
                continue;
            };
            minimum = [minimum[0].min(low[0]), minimum[1].min(low[1])];
            maximum = [maximum[0].max(high[0]), maximum[1].max(high[1])];
        }
        (minimum[0].is_finite() && maximum[0].is_finite()).then_some([minimum, maximum])
    }

    pub fn parts_in_screen_rect(&self, rect: [f32; 4]) -> Vec<InstanceId> {
        let Some(world) = self.world.as_ref() else {
            return Vec::new();
        };
        let [x, y, width, height] = rect;
        let (left, top) = (x.min(x + width), y.min(y + height));
        let (right, bottom) = (x.max(x + width), y.max(y + height));
        world
            .drawables()
            .filter(|part| part.renderable.transparency < 0.999)
            .filter_map(|part| {
                let [minimum, maximum] = self.part_screen_bounds(part.id)?;
                (minimum[0] <= right
                    && maximum[0] >= left
                    && minimum[1] <= bottom
                    && maximum[1] >= top)
                    .then_some(part.id)
            })
            .collect()
    }

    pub(super) fn part_screen_bounds(&self, id: InstanceId) -> Option<[[f32; 2]; 2]> {
        let (pose, size) = self.world.as_ref()?.object_box(id)?;
        self.box_screen_bounds(pose.position, pose.rotation, size)
    }

    pub(super) fn box_screen_bounds(
        &self,
        position: Vec3,
        rotation: Quat,
        size: Vec3,
    ) -> Option<[[f32; 2]; 2]> {
        let half = size * 0.5;
        let mut minimum = Vec3::splat(f32::INFINITY);
        let mut maximum = Vec3::splat(f32::NEG_INFINITY);
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                for z in [-1.0, 1.0] {
                    let corner = position + rotation * (half * Vec3::new(x, y, z));
                    let screen = self.world_to_screen(corner)?;
                    minimum.x = minimum.x.min(screen[0]);
                    minimum.y = minimum.y.min(screen[1]);
                    maximum.x = maximum.x.max(screen[0]);
                    maximum.y = maximum.y.max(screen[1]);
                }
            }
        }
        Some([[minimum.x, minimum.y], [maximum.x, maximum.y]])
    }

    pub fn set_mesh_selection(&mut self, selection: Option<mesh_edit::MeshSelection>) {
        self.mesh_selection = selection;
    }

    pub fn mesh_placement(&self, id: InstanceId) -> Option<mesh_edit::MeshPlacement> {
        let world = self.world.as_ref()?;
        let part = world.drawable(id)?;
        let geometry = part.mesh()?;
        Some(mesh_edit::MeshPlacement {
            position: part.world.position,
            rotation: part.world.rotation,
            scale: geometry.scale_for(part.size()),
        })
    }

    pub fn set_hovered(&mut self, hovered: Option<InstanceId>) {
        if self.hovered == hovered {
            return;
        }
        self.hovered = hovered;
        self.hovered_parts = match hovered {
            Some(id) => self.parts_of(id),
            None => Vec::new(),
        };
    }

    pub fn hovered(&self) -> Option<InstanceId> {
        self.hovered
    }
}
