use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub bounds: bool,
    pub light_ranges: bool,
    pub sound_ranges: bool,
    pub nav_areas: bool,
}

const BOUNDS: [f32; 4] = [0.62, 0.70, 0.82, 0.32];
const LIGHT_RANGE: [f32; 4] = [0.98, 0.84, 0.42, 0.38];
const SOUND_RANGE: [f32; 4] = [0.48, 0.78, 0.98, 0.38];
const NAV_AREA: [f32; 4] = [0.36, 0.86, 0.52, 0.55];

pub(crate) const MAX_MARKERS: usize = 256;

impl EditorScene {
    pub fn grid_visible(&self) -> bool {
        self.grid
    }

    pub fn markers_visible(&self) -> bool {
        self.markers
    }

    pub fn set_markers_visible(&mut self, visible: bool) {
        self.markers = visible;
    }

    pub fn shown(&self) -> Shown {
        self.shown
    }

    pub fn set_shown(&mut self, name: &str, on: bool) -> bool {
        let flag = match name {
            "bounds" => &mut self.shown.bounds,
            "lightRanges" => &mut self.shown.light_ranges,
            "soundRanges" => &mut self.shown.sound_ranges,
            "navAreas" => &mut self.shown.nav_areas,
            _ => return false,
        };
        *flag = on;
        true
    }

    pub fn colliders_visible(&self) -> bool {
        self.colliders
    }

    pub fn set_colliders_visible(&mut self, visible: bool) {
        self.colliders = visible;
    }

    pub fn points_visible(&self) -> bool {
        self.points
    }

    pub fn set_points_visible(&mut self, visible: bool) {
        self.points = visible;
    }

    pub fn set_tree_hover(
        &mut self,
        hover: Option<(
            InstanceId,
            Option<asterune_game_core::instance::object::ComponentKind>,
        )>,
    ) {
        if self.tree_hover != hover {
            self.tree_hover = hover;
        }
    }

    pub fn set_people(&mut self, people: Vec<PersonMark>) {
        self.people = people;
    }

    pub fn set_marked(&mut self, stale: Vec<InstanceId>, derived: Vec<InstanceId>) {
        if self.marked != (stale.clone(), derived.clone()) {
            self.marked = (stale, derived);
        }
    }

    /// The instance a panel row points at, lit in the view.
    pub fn tree_hovered(&self) -> Option<InstanceId> {
        self.tree_hover.map(|(id, _)| id)
    }

    pub fn marked_count(&self) -> usize {
        self.marked.0.len() + self.marked.1.len()
    }

    pub fn set_component_focus(
        &mut self,
        focus: Vec<(
            InstanceId,
            asterune_game_core::instance::object::ComponentKind,
        )>,
    ) {
        self.component_focus = focus;
    }

    pub fn guis_visible(&self) -> bool {
        self.guis
    }

    pub fn set_guis_visible(&mut self, visible: bool) {
        self.guis = visible;
    }

    pub(super) fn markers(&self) -> Vec<crate::editor_view::markers::Marker> {
        let Some(world) = self
            .world
            .as_ref()
            .filter(|_| self.markers && !self.player_view)
        else {
            return Vec::new();
        };
        self.cached_markers(world).clone()
    }

    fn cached_markers(
        &self,
        world: &World,
    ) -> std::cell::Ref<'_, Vec<crate::editor_view::markers::Marker>> {
        let revision = world.instances().global_mutation_revision();
        {
            let mut cache = self.marker_cache.borrow_mut();
            if cache.as_ref().is_none_or(|(kept, _)| *kept != revision) {
                *cache = Some((revision, crate::editor_view::markers::markers(world)));
            }
        }
        std::cell::Ref::map(self.marker_cache.borrow(), |cache| {
            &cache.as_ref().unwrap().1
        })
    }

    pub fn marker_positions(&self) -> Vec<(InstanceId, &'static str, [f32; 2])> {
        let (width, height) = self.camera.size();
        let eye = self.camera.eye();
        let markers = self.markers();
        let point = |marker: &crate::editor_view::markers::Marker| {
            marker.position.to_array().map(f32::to_bits)
        };
        let mut rows: HashMap<[u32; 3], (usize, usize)> = HashMap::with_capacity(markers.len());
        for marker in &markers {
            rows.entry(point(marker)).or_default().0 += 1;
        }
        let mut placed: Vec<(f32, InstanceId, &'static str, [f32; 2])> = markers
            .into_iter()
            .filter_map(|marker| {
                let [x, y] = self.world_to_screen(marker.position)?;
                let inside = x >= -MARKER_RADIUS
                    && y >= -MARKER_RADIUS
                    && x <= width as f32 + MARKER_RADIUS
                    && y <= height as f32 + MARKER_RADIUS;
                if !inside {
                    return None;
                }
                let (count, index) = rows.get_mut(&point(&marker))?;
                let along = *index as f32 - (*count - 1) as f32 * 0.5;
                *index += 1;
                Some((
                    marker.position.distance(eye),
                    marker.id,
                    marker.icon,
                    [x + along * MARKER_RADIUS * 2.0, y],
                ))
            })
            .collect();
        placed.sort_by(|a, b| b.0.total_cmp(&a.0));
        if placed.len() > MAX_MARKERS {
            let far = placed.len() - MAX_MARKERS;
            let mut index = 0;
            placed.retain(|(_, id, _, _)| {
                index += 1;
                index > far || self.hovered == Some(*id) || self.is_selected(*id)
            });
        }
        placed
            .into_iter()
            .map(|(_, id, icon, position)| (id, icon, position))
            .collect()
    }

    pub(super) fn marker_at(&self, x: f32, y: f32) -> Option<InstanceId> {
        self.marker_positions()
            .into_iter()
            .rev()
            .find(|(_, _, [mx, my])| {
                (mx - x).powi(2) + (my - y).powi(2) <= MARKER_RADIUS * MARKER_RADIUS
            })
            .map(|(id, _, _)| id)
    }

    pub fn set_grid_visible(&mut self, visible: bool) {
        self.grid = visible;
    }

    pub(super) fn write_overlay(&self, gfx: &Gfx) {
        if self.player_view {
            gfx.set_overlay_lines(&[], &[]);
            gfx.set_overlay_held_lines(0, || (Vec::new(), Vec::new()));
            gfx.set_overlay_grid(None);
            return;
        }
        self.build_overlay_lines(false);
        let borrowed = self.lines.borrow();
        gfx.set_overlay_lines(&borrowed.0, &borrowed.1);
        gfx.set_overlay_held_lines(self.selection_key(), || {
            let (mut occluded, mut unoccluded) = (Vec::new(), Vec::new());
            if let Some(world) = self.world.as_ref() {
                self.selection_lines(world, &mut occluded, &mut unoccluded);
            }
            (occluded, unoccluded)
        });
        gfx.set_overlay_grid(self.floor_grid());
    }

    fn all_colliders(&self) -> bool {
        self.colliders || asterune_game_core::devtools::view_shows_colliders(self.view_mode())
    }

    fn selection_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        1_u8.hash(&mut hasher);
        self.revision.hash(&mut hasher);
        self.world
            .as_ref()
            .map(|world| world.instances().global_mutation_revision())
            .hash(&mut hasher);
        self.selected.hash(&mut hasher);
        self.selected_parts.hash(&mut hasher);
        self.all_colliders().hash(&mut hasher);
        self.camera.size().hash(&mut hasher);
        self.piloted_rig().hash(&mut hasher);
        let style = &self.style;
        for colour in [style.primary, style.selected, style.collider, style.sensor] {
            colour.map(f32::to_bits).hash(&mut hasher);
        }
        hasher.finish()
    }

    fn selection_lines(
        &self,
        world: &World,
        occluded: &mut Vec<OverlayVertex>,
        unoccluded: &mut Vec<OverlayVertex>,
    ) {
        for (index, members) in self.selected_parts.iter().enumerate() {
            let colour = if index == 0 {
                self.style.primary
            } else {
                self.style.selected
            };
            if let Some((position, rotation, size)) = self.mark_box(members) {
                overlay::box_edges(position, rotation, size, colour, unoccluded);
            }
        }
        if !self.all_colliders() && !self.selected.is_empty() {
            selected_collider_lines(world, &self.style, &self.selected, occluded);
        }
        let (width, height) = self.camera.size();
        let aspect = width.max(1) as f32 / height.max(1) as f32;
        let piloted = self.piloted_rig();
        for (index, id) in self.selected.iter().enumerate() {
            let colour = if index == 0 {
                self.style.primary
            } else {
                self.style.selected
            };
            if Some(*id) == piloted {
            } else if super::rig_marks::has_rig_marks(world, *id) {
                super::rig_marks::rig_marks(world, *id, colour, aspect, unoccluded);
            }
        }
        for &id in &self.selected {
            if world.object(id).is_some()
                && world.object_box(id).is_none()
                && self.parts_of(id).is_empty()
                && let Some(pose) = world.world_pose(id)
            {
                axis_gizmo(pose.position, pose.rotation, 0.4, unoccluded);
                if let Some(stamp) = world.object(id).and_then(|object| object.terrain_stamp()) {
                    let forward = pose.rotation * Vec3::Z;
                    let turn = Quat::from_rotation_y(forward.x.atan2(forward.z));
                    let middle = pose.position + Vec3::Y * stamp.size.y * 0.5;
                    overlay::box_edges(middle, turn, stamp.size, self.style.primary, occluded);
                }
            }
        }
    }

    pub(crate) fn floor_grid(&self) -> Option<crate::render::OverlayGrid> {
        if !self.grid {
            return None;
        }
        let hole = self
            .world
            .as_ref()
            .and_then(World::terrain)
            .and_then(|terrain| terrain.field.bounds())
            .map(|(low, high)| ([low.x, low.z], [high.x, high.z]));
        Some(overlay::grid(self.camera.eye(), &self.style, hole))
    }

    pub fn overlay_counts(&self) -> (usize, usize) {
        self.build_overlay();
        let borrowed = self.lines.borrow();
        (borrowed.0.len(), borrowed.1.len())
    }

    fn person_lines(
        &self,
        person: &PersonMark,
        selected: &std::collections::HashSet<InstanceId>,
        out: &mut Vec<OverlayVertex>,
    ) {
        let colour = person.colour;
        let dragged: std::collections::HashSet<InstanceId> =
            person.dragging.iter().map(|(id, _)| *id).collect();
        for id in &person.selection {
            if selected.contains(id) || dragged.contains(id) {
                continue;
            }
            if let Some((position, rotation, size)) = self.mark_box(&self.parts_of(*id)) {
                overlay::box_edges(position, rotation, size, colour, out);
            }
        }
        for (id, transform) in &person.dragging {
            let Some(pose) = self.world.as_ref().and_then(|world| world.world_pose(*id)) else {
                continue;
            };
            if let Some((position, rotation, size)) = self.mark_box(&self.parts_of(*id)) {
                let (_, to_rotation, to_position) = transform.to_scale_rotation_translation();
                let turn = to_rotation * pose.rotation.inverse();
                let moved = to_position + turn * (position - pose.position);
                overlay::box_edges(moved, turn * rotation, size, colour, out);
            }
        }
        if let Some((point, normal)) = person.pointer {
            let normal = normal.normalize_or(Vec3::Y);
            overlay::segment(point, point + normal * POINTER_STEM, colour, out);
            let side = normal.any_orthonormal_vector();
            let other = normal.cross(side);
            let at = |step: usize| {
                let angle = step as f32 / POINTER_SIDES as f32 * std::f32::consts::TAU;
                point + (side * angle.cos() + other * angle.sin()) * POINTER_RING
            };
            for step in 0..POINTER_SIDES {
                overlay::segment(at(step), at(step + 1), colour, out);
            }
        }
    }

    pub(super) fn mark_box(&self, parts: &[InstanceId]) -> Option<(Vec3, Quat, Vec3)> {
        let world = self.world.as_ref()?;
        if let [only] = parts {
            let (pose, size) = world.object_box(*only)?;
            return Some((pose.position, pose.rotation, size));
        }
        let [min, max] = self.bounds_of(parts)?;
        Some((
            (min + max) * 0.5,
            Quat::IDENTITY,
            (max - min).max(Vec3::ZERO),
        ))
    }

    pub(super) fn build_overlay(&self) {
        self.build_overlay_lines(true);
    }

    fn build_overlay_lines(&self, with_selection: bool) {
        let mut borrowed = self.lines.borrow_mut();
        let (occluded, unoccluded) = &mut *borrowed;
        occluded.clear();
        unoccluded.clear();
        for ghost in &self.ghosts {
            let base = if ghost.offset < 0 {
                self.style.ghost_past
            } else {
                self.style.ghost_future
            };
            let fade = ghost.offset.unsigned_abs().max(1) as f32;
            let colour = [base[0], base[1], base[2], base[3] / fade];
            for (position, rotation, size) in &ghost.boxes {
                overlay::box_edges(*position, *rotation, *size, colour, unoccluded);
            }
        }
        for path in &self.paths {
            let colour = self.style.ghost_future;
            for pair in path.points.windows(2) {
                overlay::segment(
                    pair[0],
                    pair[1],
                    [colour[0], colour[1], colour[2], 0.9],
                    unoccluded,
                );
            }
            for (index, point) in path.points.iter().enumerate() {
                let (size, tint) = if index == path.now {
                    (0.12, self.style.primary)
                } else {
                    (0.03, colour)
                };
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    overlay::segment(*point - axis * size, *point + axis * size, tint, unoccluded);
                }
            }
        }
        if let Some(world) = self.world.as_ref() {
            let selected: std::collections::HashSet<InstanceId> =
                self.selected.iter().copied().collect();
            if self.hovered.is_some_and(|id| !selected.contains(&id))
                && let Some((position, rotation, size)) = self.mark_box(&self.hovered_parts)
            {
                overlay::box_edges(position, rotation, size, self.style.hovered, unoccluded);
            }
            if with_selection {
                self.selection_lines(world, occluded, unoccluded);
            }
            if self.all_colliders() {
                collider_lines(world, &self.style, |_| true, occluded);
            }
            for (id, kind) in &self.component_focus {
                component_gizmo(world, *id, *kind, &self.style, unoccluded);
            }
            for person in &self.people {
                self.person_lines(person, &selected, unoccluded);
            }
            for (ids, colour) in [
                (&self.marked.1, self.style.derived),
                (&self.marked.0, self.style.stale),
            ] {
                for id in ids.iter().filter(|id| !selected.contains(id)) {
                    if let Some((position, rotation, size)) = self.mark_box(&[*id]) {
                        overlay::box_edges(position, rotation, size, colour, unoccluded);
                    }
                }
            }
            if let Some((id, kind)) = self.tree_hover {
                match kind {
                    Some(kind) => {
                        let hovered = OverlayStyle {
                            primary: self.style.hovered,
                            ..self.style.clone()
                        };
                        component_gizmo(world, id, kind, &hovered, unoccluded);
                    }
                    None if !selected.contains(&id) => {
                        if let Some((position, rotation, size)) = self.mark_box(&[id]) {
                            overlay::box_edges(
                                position,
                                rotation,
                                size,
                                self.style.hovered,
                                unoccluded,
                            );
                        }
                    }
                    None => {}
                }
            }
            if self.points {
                for (id, object) in world.objects() {
                    if object.kinds().next().is_none()
                        && !selected.contains(&id)
                        && let Some(pose) = world.world_pose(id)
                    {
                        axis_gizmo(pose.position, pose.rotation, 0.2, unoccluded);
                    }
                }
            }
            let pointed = self.hovered.into_iter().filter(|id| !selected.contains(id));
            for id in pointed {
                if world.object(id).is_some()
                    && world.object_box(id).is_none()
                    && self.parts_of(id).is_empty()
                    && let Some(pose) = world.world_pose(id)
                {
                    axis_gizmo(pose.position, pose.rotation, 0.4, unoccluded);
                }
            }
            if self.shown.bounds {
                for (id, _) in world.objects() {
                    if !selected.contains(&id)
                        && let Some((pose, size)) = world.object_box(id)
                    {
                        overlay::box_edges(pose.position, pose.rotation, size, BOUNDS, unoccluded);
                    }
                }
            }
            if self.shown.nav_areas {
                for (id, object) in world.objects() {
                    if object.nav_area().is_some()
                        && let Some((pose, size)) = world.object_box(id)
                    {
                        overlay::box_edges(
                            pose.position,
                            pose.rotation,
                            size,
                            NAV_AREA,
                            unoccluded,
                        );
                    }
                }
            }
            if self.shown.light_ranges || self.shown.sound_ranges {
                for marker in self.cached_markers(world).iter() {
                    let colour = match marker.icon {
                        "audio" if self.shown.sound_ranges => SOUND_RANGE,
                        "light" | "spot-light" | "panel-light" if self.shown.light_ranges => {
                            LIGHT_RANGE
                        }
                        _ => continue,
                    };
                    if !selected.contains(&marker.id) {
                        crate::editor_view::markers::extent_lines(marker, colour, occluded);
                    }
                }
            }
            if self.markers {
                for marker in self.cached_markers(world).iter() {
                    let colour = if self.selected.first() == Some(&marker.id) {
                        self.style.primary
                    } else if selected.contains(&marker.id) {
                        self.style.selected
                    } else if self.hovered == Some(marker.id) {
                        self.style.hovered
                    } else {
                        continue;
                    };
                    crate::editor_view::markers::extent_lines(marker, colour, unoccluded);
                }
            }
            if let Some((centre, rotation, size)) = self.entity_mark {
                overlay::box_edges(centre, rotation, size, self.style.primary, unoccluded);
            }
            self.curve_marks(world, &selected, occluded, unoccluded);
            self.terrain_marks(occluded, unoccluded);
            if let Some(selection) = self.mesh_selection.as_ref()
                && let (Some(part), Some(placement)) = (
                    world.drawable(selection.part),
                    self.mesh_placement(selection.part),
                )
                && let Some(geometry) = part.mesh()
            {
                mesh_edit::mesh_marks(
                    geometry.mesh(),
                    placement,
                    selection,
                    &self.mesh_style,
                    unoccluded,
                );
            }
        }
    }

    pub(super) fn terrain_marks(
        &self,
        occluded: &mut Vec<OverlayVertex>,
        unoccluded: &mut Vec<OverlayVertex>,
    ) {
        let lift = |colour: [f32; 3], alpha: f32| -> [f32; 4] {
            let mix = |c: f32| c + (1.0 - c) * 0.35;
            [mix(colour[0]), mix(colour[1]), mix(colour[2]), alpha]
        };
        if let Some(region) = self.terrain().and_then(|terrain| terrain.region()) {
            let size = region.max - region.min;
            let centre = (region.min + region.max) * 0.5;
            let [r, g, b, opacity] = region.color;
            let opacity = opacity.clamp(0.0, 1.0);
            overlay::box_edges(centre, Quat::IDENTITY, size, [r, g, b, opacity], occluded);
            overlay::box_edges(
                centre,
                Quat::IDENTITY,
                size,
                [r, g, b, 0.45 * opacity],
                unoccluded,
            );
            let y = region
                .level
                .unwrap_or(region.min.y)
                .clamp(region.min.y, region.max.y);
            let covered = self
                .world
                .as_ref()
                .and_then(World::terrain)
                .and_then(|terrain| terrain.field.bounds())
                .is_some_and(|(low, high)| {
                    low.x < region.max.x
                        && high.x > region.min.x
                        && low.z < region.max.z
                        && high.z > region.min.z
                });
            let hatch = [r, g, b, if covered { 0.16 } else { 0.45 } * opacity];
            const DIVISIONS: usize = 8;
            for index in 0..=DIVISIONS {
                let t = index as f32 / DIVISIONS as f32;
                let x = region.min.x + size.x * t;
                let z = region.min.z + size.z * t;
                overlay::segment(
                    Vec3::new(x, y, region.min.z),
                    Vec3::new(x, y, region.max.z),
                    hatch,
                    unoccluded,
                );
                overlay::segment(
                    Vec3::new(region.min.x, y, z),
                    Vec3::new(region.max.x, y, z),
                    hatch,
                    unoccluded,
                );
            }
        }
        let Some(brush) = self.terrain().and_then(|terrain| terrain.brush()) else {
            return;
        };
        let colour = brush.color;
        let (right, up, _) = self.camera.basis();
        let flat = (Vec3::X, Vec3::Z);
        let turn = Quat::from_rotation_y(brush.yaw);
        if brush.ground {
            overlay::ring(
                brush.center,
                flat,
                brush.radius,
                lift(colour, 0.95),
                false,
                unoccluded,
            );
            let core = brush.radius * (1.0 - brush.falloff);
            if core > 0.2 && brush.falloff > 0.02 {
                overlay::ring(
                    brush.center,
                    flat,
                    core,
                    lift(colour, 0.5),
                    true,
                    unoccluded,
                );
            }
        }
        let faint = lift(colour, 0.32);
        match brush.shape {
            1 => overlay::box_edges(
                brush.center,
                turn,
                Vec3::splat(brush.radius * 2.0),
                faint,
                unoccluded,
            ),
            2 => {
                let high = Vec3::Y * brush.half_height;
                overlay::ring(
                    brush.center + high,
                    flat,
                    brush.radius,
                    faint,
                    false,
                    unoccluded,
                );
                overlay::ring(
                    brush.center - high,
                    flat,
                    brush.radius,
                    faint,
                    false,
                    unoccluded,
                );
                let side = right.with_y(0.0).normalize_or(Vec3::X) * brush.radius;
                for edge in [side, -side] {
                    overlay::segment(
                        brush.center + edge + high,
                        brush.center + edge - high,
                        faint,
                        unoccluded,
                    );
                }
            }
            _ => overlay::ring(
                brush.center,
                (right, up),
                brush.radius,
                faint,
                false,
                unoccluded,
            ),
        }
    }
}

fn collider_lines(
    world: &World,
    style: &OverlayStyle,
    keep: impl Fn(&asterune_game_core::physics::ColliderDesc) -> bool,
    out: &mut Vec<OverlayVertex>,
) {
    let scene = world.physics_scene();
    for desc in scene.colliders().filter(|desc| keep(desc)) {
        collider_outline(desc, style, out);
    }
}

fn collider_outline(
    desc: &asterune_game_core::physics::ColliderDesc,
    style: &OverlayStyle,
    out: &mut Vec<OverlayVertex>,
) {
    let primitive = desc.primitive();
    let colour = if desc.sensor {
        style.sensor
    } else {
        style.collider
    };
    let (position, rotation, size) = (primitive.position, primitive.rotation, primitive.size);
    if primitive.shape == asterune_game_core::instance::object::Shape::Ball {
        let radius = size.max_element() * 0.5;
        for (u, v) in [(Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z), (Vec3::Z, Vec3::X)] {
            overlay::ring(
                position,
                (rotation * u, rotation * v),
                radius,
                colour,
                false,
                out,
            );
        }
    } else {
        overlay::box_edges(position, rotation, size, colour, out);
    }
}

fn selected_collider_lines(
    world: &World,
    style: &OverlayStyle,
    ids: &[InstanceId],
    out: &mut Vec<OverlayVertex>,
) {
    let scene = world.physics_scene();
    let mut drawn = std::collections::HashSet::new();
    for id in ids {
        for desc in scene
            .collider(*id)
            .into_iter()
            .chain(scene.body_colliders(*id))
        {
            if drawn.insert(desc.id) {
                collider_outline(desc, style, out);
            }
        }
    }
}

fn component_gizmo(
    world: &World,
    id: InstanceId,
    kind: asterune_game_core::instance::object::ComponentKind,
    style: &OverlayStyle,
    out: &mut Vec<OverlayVertex>,
) {
    use asterune_game_core::instance::object::ComponentKind as K;
    let Some(pose) = world.world_pose(id) else {
        return;
    };
    match kind {
        K::Collider => {
            let lit = OverlayStyle {
                collider: style.primary,
                sensor: style.primary,
                ..style.clone()
            };
            collider_lines(world, &lit, |desc| desc.id == id, out);
        }
        K::Geometry => {
            if let Some((frame, size)) = world.object_box(id) {
                overlay::box_edges(frame.position, frame.rotation, size, style.primary, out);
            }
        }
        K::RigidBody => {
            let arena = world.instances();
            let centre = asterune_game_core::instance::composition::body_mass(arena, id)
                .map_or(pose.position, |mass| {
                    pose.position + pose.rotation * mass.center
                });
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                overlay::segment(
                    centre - axis * 0.25,
                    centre + axis * 0.25,
                    style.primary,
                    out,
                );
            }
            if let Some(object) = world.object(id)
                && let Some(body) = object.body.as_deref()
                && body.linear_velocity.length_squared() > 1e-6
            {
                let tip = centre + body.linear_velocity * 0.25;
                arrow(centre, tip, style.primary, out);
            }
        }
        K::Trigger => {
            let Some(object) = world.object(id) else {
                return;
            };
            let size = object.size();
            if object.trigger().is_some_and(|trigger| trigger.below) {
                let top = pose.position + Vec3::Y * size.y * 0.5;
                arrow(top, top - Vec3::Y * 1.2, style.primary, out);
            } else if object.collider.is_none() {
                overlay::box_edges(pose.position, pose.rotation, size, style.primary, out);
            }
        }
        _ => {}
    }
}

fn arrow(from: Vec3, tip: Vec3, colour: [f32; 4], out: &mut Vec<OverlayVertex>) {
    overlay::segment(from, tip, colour, out);
    let along = (tip - from).normalize_or_zero();
    if along == Vec3::ZERO {
        return;
    }
    let side = along.any_orthonormal_vector();
    let back = tip - along * 0.2;
    for direction in [side, -side, along.cross(side), -along.cross(side)] {
        overlay::segment(tip, back + direction * 0.08, colour, out);
    }
}

fn axis_gizmo(position: Vec3, rotation: Quat, length: f32, out: &mut Vec<OverlayVertex>) {
    for (axis, colour) in [
        (Vec3::X, [0.92, 0.30, 0.30, 1.0]),
        (Vec3::Y, [0.40, 0.86, 0.40, 1.0]),
        (Vec3::Z, [0.36, 0.56, 0.98, 1.0]),
    ] {
        overlay::segment(position, position + rotation * axis * length, colour, out);
    }
}

const POINTER_RING: f32 = 0.2;
const POINTER_SIDES: usize = 16;
const POINTER_STEM: f32 = 0.25;

#[derive(Clone, Debug, PartialEq)]
pub struct PersonMark {
    pub colour: [f32; 4],
    pub selection: Vec<InstanceId>,
    pub pointer: Option<(Vec3, Vec3)>,
    pub hovered: Option<InstanceId>,
    pub dragging: Vec<(InstanceId, glam::Affine3A)>,
    pub camera: Option<(Vec3, Quat)>,
    pub opacity: f32,
    pub lit: bool,
    pub shape: u8,
}

impl Default for PersonMark {
    fn default() -> Self {
        Self {
            colour: [1.0; 4],
            selection: Vec::new(),
            pointer: None,
            hovered: None,
            dragging: Vec::new(),
            camera: None,
            opacity: 1.0,
            lit: false,
            shape: 0,
        }
    }
}
