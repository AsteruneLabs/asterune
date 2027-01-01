use super::*;
use crate::instance::object::{BuiltinComponent, ComponentKind, ObjectComponent, Pose};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinError {
    Missing,
    NotAnObject,
    NotAGuiElement(ComponentKind),
    AlreadyPresent(ComponentKind),
    Absent(ComponentKind),
    Required {
        kind: ComponentKind,
        by: ComponentKind,
    },
    Requires {
        kind: ComponentKind,
        needs: ComponentKind,
    },
    Conflicts {
        kind: ComponentKind,
        with: ComponentKind,
    },
    WrongHost {
        kind: ComponentKind,
        host: crate::instance::object::Host,
    },
}

impl std::fmt::Display for BuiltinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str("the instance no longer exists"),
            Self::NotAnObject => f.write_str("it carries no built-in components"),
            Self::NotAGuiElement(kind) => write!(f, "{} goes on a GUI element", kind.name()),
            Self::AlreadyPresent(kind) => write!(f, "it already has a {}", kind.name()),
            Self::Absent(kind) => write!(f, "it has no {}", kind.name()),
            Self::Required { kind, by } => {
                write!(
                    f,
                    "its {} needs its {}; remove that first",
                    by.name(),
                    kind.name()
                )
            }
            Self::Requires { kind, needs } => {
                write!(
                    f,
                    "a {} needs a {} on the same Object",
                    kind.name(),
                    needs.name()
                )
            }
            Self::Conflicts { kind, with } => {
                write!(
                    f,
                    "a {} cannot go beside its {}; remove that first",
                    kind.name(),
                    with.name()
                )
            }
            Self::WrongHost { kind, host } => {
                let on: Vec<&str> = kind.info().on.iter().map(|host| host.name()).collect();
                write!(
                    f,
                    "a {} goes on {}, not on a {}",
                    kind.name(),
                    on.join(" or "),
                    host.name()
                )
            }
        }
    }
}

impl std::error::Error for BuiltinError {}

#[inline]
fn object_of(node: &InstanceNode) -> Option<&ObjectComponent> {
    match &node.component {
        InstanceComponent::Object(object) => Some(object),
        _ => None,
    }
}

impl InstanceArena {
    #[inline]
    pub fn object(&self, id: InstanceId) -> Option<&ObjectComponent> {
        object_of(self.get(id)?)
    }

    pub fn object_mut(&mut self, id: InstanceId) -> Option<&mut ObjectComponent> {
        match &mut self.get_mut(id)?.component {
            InstanceComponent::Object(object) => Some(object),
            _ => None,
        }
    }

    pub fn is_object(&self, id: InstanceId) -> bool {
        self.object(id).is_some()
    }

    pub fn parent_object(&self, id: InstanceId) -> Option<InstanceId> {
        let mut cursor = self.node(id)?.parent;
        while let Some(current) = cursor {
            let node = self.node(current)?;
            if object_of(node).is_some() {
                return Some(current);
            }
            cursor = node.parent;
        }
        None
    }

    pub fn world_pose(&self, id: InstanceId) -> Option<Pose> {
        let slot = self.slot_of(id)?;
        let node = self.nodes.get(slot)?.as_deref()?;
        let object = object_of(node)?;
        if object.world_authoritative() {
            return Some(object.frame);
        }
        if self.poses.is_clean() {
            return Some(self.poses.get(slot));
        }
        Some(self.compose_world(id))
    }

    pub fn frame_of(&self, id: InstanceId) -> Pose {
        if let Some(pose) = self.world_pose(id) {
            return pose;
        }
        self.parent_world(id)
    }

    pub fn parent_world(&self, id: InstanceId) -> Pose {
        self.parent_object(id)
            .and_then(|parent| self.world_pose(parent))
            .unwrap_or(Pose::IDENTITY)
    }

    pub fn local_frame(&self, id: InstanceId) -> Option<Pose> {
        let object = self.object(id)?;
        if object.world_authoritative() {
            Some(self.parent_world(id).relative(object.frame))
        } else {
            Some(object.frame)
        }
    }

    fn compose_world(&self, id: InstanceId) -> Pose {
        let mut world = Pose::IDENTITY;
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            let Some(node) = self.node(current) else {
                break;
            };
            if let Some(object) = object_of(node) {
                world = object.frame.mul(world);
                if object.world_authoritative() {
                    break;
                }
            }
            cursor = node.parent;
        }
        world
    }

    pub(crate) fn mark_pose(&mut self, id: InstanceId) {
        self.poses.mark(id);
    }

    pub fn flush_poses(&mut self) {
        if self.poses.is_clean() {
            return;
        }
        let (roots, written) = self.poses.take_dirty_buffers();
        let multiple_roots = roots.len() > 1;
        let mut stack: Vec<(InstanceId, Pose)> = Vec::new();
        for &root in &roots {
            let Some(slot) = slot_in(&self.nodes, &self.slots, root) else {
                continue;
            };
            let Some(node) = self.nodes.get(slot).and_then(Option::as_deref) else {
                continue;
            };
            let body_frame = object_of(node)
                .filter(|object| object.world_authoritative())
                .map(|object| object.frame);
            if let Some(world) = body_frame
                && node.children.is_empty()
            {
                if self.poses.set(slot, world) {
                    self.poses.note_changed(root);
                }
                continue;
            }
            if body_frame.is_none() && multiple_roots && self.written_above(root, &written) {
                continue;
            }
            let parent = if body_frame.is_some() {
                Pose::IDENTITY
            } else {
                self.parent_world_from_table(root)
            };
            stack.push((root, parent));
            let (nodes, slots, poses) = (&self.nodes, &self.slots, &mut self.poses);
            while let Some((id, parent_world)) = stack.pop() {
                let Some(slot) = slot_in(nodes, slots, id) else {
                    continue;
                };
                let Some(node) = nodes.get(slot).and_then(Option::as_deref) else {
                    continue;
                };
                let world = match object_of(node) {
                    Some(object) if object.world_authoritative() => {
                        if id != root {
                            continue;
                        }
                        Some(object.frame)
                    }
                    Some(object) => Some(parent_world.mul(object.frame)),
                    None => None,
                };
                if let Some(world) = world
                    && poses.set(slot, world)
                {
                    poses.note_changed(id);
                }
                let base = world.unwrap_or(parent_world);
                for child in node.children.iter().rev() {
                    stack.push((*child, base));
                }
            }
        }
        self.poses.restore_dirty_buffers(roots, written);
    }

    fn written_above(&self, id: InstanceId, written: &HashSet<InstanceId, BuildIdHasher>) -> bool {
        let mut cursor = self.node(id).and_then(|node| node.parent);
        while let Some(current) = cursor {
            let Some(node) = self.node(current) else {
                return false;
            };
            if written.contains(&current) {
                return true;
            }
            if object_of(node).is_some_and(ObjectComponent::world_authoritative) {
                return false;
            }
            cursor = node.parent;
        }
        false
    }

    fn parent_world_from_table(&self, id: InstanceId) -> Pose {
        let Some(parent) = self.parent_object(id) else {
            return Pose::IDENTITY;
        };
        match self.object(parent) {
            Some(object) if object.world_authoritative() => object.frame,
            Some(_) => self
                .slot_of(parent)
                .map_or(Pose::IDENTITY, |slot| self.poses.get(slot)),
            None => Pose::IDENTITY,
        }
    }

    pub fn poses_changed_since(
        &self,
        revision: u64,
    ) -> Option<impl Iterator<Item = InstanceId> + '_> {
        self.poses.changed_since(revision)
    }

    pub fn pose_revision(&self) -> u64 {
        self.poses.revision()
    }

    fn write_frame(&mut self, id: InstanceId, frame: Pose) -> bool {
        let Some(InstanceComponent::Object(object)) = self.node(id).map(|node| &node.component)
        else {
            return false;
        };
        if object.frame == frame {
            return true;
        }
        let revision = self.note_builtin_write(id, None);
        let Some(node) = self.node_mut(id) else {
            return false;
        };
        node.mutation_revision.set(revision);
        if let InstanceComponent::Object(object) = &mut node.component {
            object.frame = frame;
        }
        self.mark_pose(id);
        true
    }

    pub fn set_owner_cooldown(&mut self, id: InstanceId, cooldown: f32) {
        if let Some(InstanceComponent::Object(object)) =
            self.node_mut(id).map(|node| &mut node.component)
            && let Some(body) = object.body.as_deref_mut()
        {
            body.owner_cooldown = cooldown;
        }
    }

    fn write_motion_frame(&mut self, id: InstanceId, frame: Pose) {
        self.mutation_revision = self.mutation_revision.wrapping_add(1);
        self.motion_writes = self.motion_writes.wrapping_add(1);
        let revision = self.mutation_revision;
        self.log_frame_write(revision, id);
        if let Some(InstanceComponent::Object(object)) =
            self.node_mut(id).map(|node| &mut node.component)
        {
            object.frame = frame;
        }
        self.mark_pose(id);
    }

    fn note_placed(&mut self, id: InstanceId) {
        if let Some(InstanceComponent::Object(object)) =
            self.node_mut(id).map(|node| &mut node.component)
        {
            object.placed = true;
        }
    }

    pub fn set_world_frame(&mut self, id: InstanceId, world: Pose) -> bool {
        let Some(object) = self.object(id) else {
            return false;
        };
        let frame = if object.world_authoritative() {
            world
        } else {
            self.parent_world(id).relative(world)
        };
        self.note_placed(id);
        self.write_frame(id, frame)
    }

    pub fn set_body_motion(
        &mut self,
        id: InstanceId,
        frame: Pose,
        linear: glam::Vec3,
        angular: glam::Vec3,
    ) -> bool {
        let Some(object) = self.object(id) else {
            return false;
        };
        let Some(body) = object.body.as_deref() else {
            return false;
        };
        let moved = object.frame != frame;
        let sped = body.linear_velocity != linear || body.angular_velocity != angular;
        if !moved && !sped {
            return true;
        }
        if moved {
            self.write_motion_frame(id, frame);
        } else {
            self.mutation_revision = self.mutation_revision.wrapping_add(1);
            self.motion_writes = self.motion_writes.wrapping_add(1);
            let revision = self.mutation_revision;
            self.log_frame_write(revision, id);
        }
        if sped
            && let Some(node) = self.node_mut(id)
            && let InstanceComponent::Object(object) = &mut node.component
            && let Some(body) = object.body.as_deref_mut()
        {
            body.linear_velocity = linear;
            body.angular_velocity = angular;
        }
        true
    }

    pub fn set_local_frame(&mut self, id: InstanceId, local: Pose) -> bool {
        let Some(object) = self.object(id) else {
            return false;
        };
        let frame = if object.world_authoritative() {
            self.parent_world(id).mul(local)
        } else {
            local
        };
        self.write_frame(id, frame)
    }

    pub fn pivot_to(&mut self, id: InstanceId, world: Pose) -> bool {
        let Some(current) = self.world_pose(id) else {
            return false;
        };
        self.move_bodies_below(id, world.mul(current.inverse()));
        self.set_world_frame(id, world)
    }

    pub(crate) fn move_bodies_below(&mut self, id: InstanceId, delta: Pose) {
        let bodies: Vec<InstanceId> = self
            .walk_descendants(id)
            .filter(|child| {
                self.object(*child)
                    .is_some_and(ObjectComponent::world_authoritative)
            })
            .collect();
        for body in bodies {
            if let Some(frame) = self.object(body).map(|object| object.frame) {
                self.write_frame(body, delta.mul(frame));
            }
        }
    }

    pub(super) fn keep_world_across_move(
        &mut self,
        id: InstanceId,
        new_parent: Option<InstanceId>,
    ) -> Option<Pose> {
        let object = self.object(id)?;
        if object.world_authoritative() {
            use crate::instance::object::{BodyMode, KinematicTarget};
            let follows = object.body.as_deref().is_some_and(|body| {
                body.mode == BodyMode::Kinematic && body.target == KinematicTarget::Parent
            });
            if follows && let Some(world) = self.world_pose(id) {
                let offset = self.parent_frame_for(new_parent).relative(world);
                let _ = self.edit_builtin(id, ComponentKind::RigidBody, |object| {
                    if let Some(body) = object.body.as_deref_mut() {
                        body.parent_offset = offset;
                    }
                });
            }
            return None;
        }
        if !object.placed {
            if let Some(InstanceComponent::Object(object)) =
                self.node_mut(id).map(|node| &mut node.component)
            {
                object.placed = true;
            }
            return None;
        }
        let world = self.world_pose(id)?;
        Some(self.parent_frame_for(new_parent).relative(world))
    }

    fn parent_frame_for(&self, parent: Option<InstanceId>) -> Pose {
        parent
            .map(|parent| {
                if self.is_object(parent) {
                    self.world_pose(parent).unwrap_or(Pose::IDENTITY)
                } else {
                    self.frame_of(parent)
                }
            })
            .unwrap_or(Pose::IDENTITY)
    }

    pub(super) fn settle_moved_frame(&mut self, id: InstanceId, local: Option<Pose>) {
        if let Some(local) = local {
            self.write_frame(id, local);
        }
        self.mark_pose(id);
    }

    pub(super) fn note_builtin_write(
        &mut self,
        id: InstanceId,
        kind: Option<ComponentKind>,
    ) -> u64 {
        self.mutation_revision = self.mutation_revision.wrapping_add(1);
        let revision = self.mutation_revision;
        match kind {
            Some(kind) => self.log_builtin_write(kind, revision, id),
            None => self.log_frame_write(revision, id),
        }
        if let Some(parent) = self.node(id).and_then(|node| node.parent)
            && let Some(parent_node) = self.node(parent)
        {
            parent_node.mutation_revision.set(revision);
        }
        revision
    }

    pub(super) fn log_builtin_write(&mut self, kind: ComponentKind, revision: u64, id: InstanceId) {
        self.class_revision[ComponentClass::Object as usize] = revision;
        self.builtin_log.write(kind.index() + 1, revision, id);
        self.builtin_log.write(ANY_LANE, revision, id);
        if kind == ComponentKind::Collider || kind == ComponentKind::RigidBody {
            self.collision_revision = revision;
        }
    }

    pub(super) fn log_frame_write(&mut self, revision: u64, id: InstanceId) {
        self.class_revision[ComponentClass::Object as usize] = revision;
        self.builtin_log.write(0, revision, id);
        self.builtin_log.write(ANY_LANE, revision, id);
    }

    pub(super) fn log_object_write_all(&mut self, revision: u64, id: InstanceId) {
        self.class_revision[ComponentClass::Object as usize] = revision;
        self.collision_revision = revision;
        self.builtin_log.write(WHOLE_LANE, revision, id);
        self.builtin_log.write(ANY_LANE, revision, id);
        self.poses.mark(id);
    }

    pub fn objects_written_since(
        &self,
        revision: u64,
    ) -> Option<impl Iterator<Item = InstanceId> + '_> {
        self.builtin_log.since(ANY_LANE, revision)
    }

    pub fn builtin_written_since(
        &self,
        kind: ComponentKind,
        revision: u64,
    ) -> Option<impl Iterator<Item = InstanceId> + '_> {
        self.builtin_log.since_or_whole(kind.index() + 1, revision)
    }

    pub fn builtin_revision(&self, kind: ComponentKind) -> u64 {
        self.builtin_log
            .last(kind.index() + 1)
            .max(self.builtin_log.last(WHOLE_LANE))
    }

    pub fn components_written_since(
        &self,
        revision: u64,
    ) -> Option<impl Iterator<Item = InstanceId> + '_> {
        let lanes = (1..=WHOLE_LANE)
            .map(|lane| self.builtin_log.since(lane, revision))
            .collect::<Option<Vec<_>>>()?;
        Some(lanes.into_iter().flatten())
    }

    pub fn render_components_written_since(
        &self,
        revision: u64,
    ) -> Option<impl Iterator<Item = InstanceId> + '_> {
        let body_lane = ComponentKind::RigidBody.index() + 1;
        let lanes = (1..=WHOLE_LANE)
            .filter(|&lane| lane != body_lane)
            .map(|lane| self.builtin_log.since(lane, revision))
            .collect::<Option<Vec<_>>>()?;
        Some(lanes.into_iter().flatten())
    }

    pub fn frames_written_since(
        &self,
        revision: u64,
    ) -> Option<impl Iterator<Item = InstanceId> + '_> {
        self.builtin_log.since_or_whole(0, revision)
    }

    pub fn builtin_kinds(&self, id: InstanceId) -> Vec<ComponentKind> {
        if let Some(object) = self.object(id) {
            return object.kinds().collect();
        }
        if let Some(components) = self.environment_components(id) {
            return components.kinds().collect();
        }
        self.gui_components(id)
            .map(|components| components.kinds().map(ComponentKind::of_gui).collect())
            .unwrap_or_default()
    }

    pub fn fresh_builtin(&self, id: InstanceId, kind: ComponentKind) -> Option<BuiltinComponent> {
        if !self.can_carry(id, kind) {
            return None;
        }
        Some(match self.object(id) {
            Some(object) => BuiltinComponent::default_on(kind, object),
            None => BuiltinComponent::default_of(kind),
        })
    }

    pub fn builtin_value(&self, id: InstanceId, kind: ComponentKind) -> Option<BuiltinComponent> {
        if kind.environment() {
            return self
                .environment_components(id)?
                .get(kind)
                .map(|component| BuiltinComponent::Environment(Box::new(component.clone())));
        }
        match kind.gui() {
            Some(gui) => self
                .gui_components(id)?
                .get(gui)
                .map(|component| BuiltinComponent::Gui(Box::new(component.clone()))),
            None => self.object(id)?.get(kind),
        }
    }

    pub fn replace_builtin(&mut self, id: InstanceId, mut value: BuiltinComponent) -> bool {
        let kind = value.kind();
        let Some(stamp) = self.builtin_stamp(id, kind) else {
            return false;
        };
        value.set_stamp(stamp);
        match value {
            BuiltinComponent::Gui(component) => self
                .edit_gui_component(id, component.kind, move |held| *held = *component)
                .is_some(),
            BuiltinComponent::Environment(component) => self
                .edit_environment_component(id, kind, move |held| *held = *component)
                .is_some(),
            value => self
                .edit_builtin(id, kind, move |object| object.insert(value, stamp))
                .is_some(),
        }
    }

    pub fn has_builtin(&self, id: InstanceId, kind: ComponentKind) -> bool {
        self.builtin_stamp(id, kind).is_some()
    }

    pub fn builtin_stamp(&self, id: InstanceId, kind: ComponentKind) -> Option<u64> {
        if kind.environment() {
            return self
                .environment_components(id)?
                .get(kind)
                .map(|component| component.stamp);
        }
        match kind.gui() {
            Some(gui) => self
                .gui_components(id)?
                .get(gui)
                .map(|component| component.stamp),
            None => self.object(id)?.stamp(kind),
        }
    }

    pub fn builtin_host(&self, id: InstanceId) -> Option<crate::instance::object::Host> {
        if self.object(id).is_some() {
            Some(crate::instance::object::Host::Object)
        } else if let Some(host) = self.environment_host(id) {
            Some(host)
        } else {
            self.gui_components(id)
                .map(|_| crate::instance::object::Host::Gui)
        }
    }

    pub fn can_carry(&self, id: InstanceId, kind: ComponentKind) -> bool {
        use crate::instance::object::Host;
        let volume = || {
            self.object(id)
                .is_some_and(|object| object.volume().is_some())
        };
        self.builtin_host(id).is_some_and(|host| {
            kind.info().lives_on(host) || (kind.info().lives_on(Host::Volume) && volume())
        })
    }

    pub(super) fn next_builtin_stamp(&mut self) -> u64 {
        self.builtin_stamps += 1;
        self.builtin_stamps
    }

    pub fn add_builtin(
        &mut self,
        id: InstanceId,
        builtin: BuiltinComponent,
    ) -> Result<u64, BuiltinError> {
        let kind = builtin.kind();
        if self.object(id).is_some() && kind.environment() {
            use crate::instance::object::Host;
            if !kind.info().lives_on(Host::Volume) {
                let host = Host::Object;
                return Err(BuiltinError::WrongHost { kind, host });
            }
            if !self.has_builtin(id, ComponentKind::Volume) {
                let needs = ComponentKind::Volume;
                return Err(BuiltinError::Requires { kind, needs });
            }
        } else if let BuiltinComponent::Environment(component) = builtin {
            let host = self.builtin_host(id).ok_or(BuiltinError::Missing)?;
            if !kind.info().lives_on(host) {
                return Err(BuiltinError::WrongHost { kind, host });
            }
            if self.has_builtin(id, kind) {
                return Err(BuiltinError::AlreadyPresent(kind));
            }
            return self
                .add_environment_component(id, *component)
                .ok_or(BuiltinError::Missing);
        }
        if let BuiltinComponent::Gui(component) = builtin {
            let components = self.gui_components(id).ok_or_else(|| {
                if self.get(id).is_none() {
                    BuiltinError::Missing
                } else {
                    BuiltinError::NotAGuiElement(kind)
                }
            })?;
            if components.has(component.kind) {
                return Err(BuiltinError::AlreadyPresent(kind));
            }
            return self
                .add_gui_component(id, *component)
                .ok_or(BuiltinError::Missing);
        }
        let object = self
            .get(id)
            .ok_or(BuiltinError::Missing)
            .and_then(|node| object_of(node).ok_or(BuiltinError::NotAnObject))?;
        if object.has(kind) {
            return Err(BuiltinError::AlreadyPresent(kind));
        }
        if let Some(needs) = builtin.needs().find(|needs| !object.has(*needs)) {
            return Err(BuiltinError::Requires { kind, needs });
        }
        if let Some(with) = ComponentKind::ALL
            .iter()
            .copied()
            .find(|other| object.has(*other) && kind.conflicts_with(*other))
        {
            return Err(BuiltinError::Conflicts { kind, with });
        }
        let world = (kind == ComponentKind::RigidBody)
            .then(|| self.world_pose(id))
            .flatten();
        let stamp = self.next_builtin_stamp();
        let revision = self.note_builtin_write(id, Some(kind));
        let node = self.node_mut(id).ok_or(BuiltinError::Missing)?;
        node.mutation_revision.set(revision);
        let InstanceComponent::Object(object) = &mut node.component else {
            return Err(BuiltinError::NotAnObject);
        };
        object.insert(builtin, stamp);
        if let Some(world) = world {
            object.frame = world;
            self.log_frame_write(revision, id);
        }
        self.note_builtin_topology(id, kind);
        Ok(stamp)
    }

    pub fn remove_builtin(
        &mut self,
        id: InstanceId,
        kind: ComponentKind,
    ) -> Result<BuiltinComponent, BuiltinError> {
        if kind.environment() && self.object(id).is_none() {
            if self.environment_components(id).is_none() {
                return Err(match self.builtin_host(id) {
                    None if self.get(id).is_none() => BuiltinError::Missing,
                    None => BuiltinError::NotAnObject,
                    Some(host) => BuiltinError::WrongHost { kind, host },
                });
            }
            return self
                .remove_environment_component(id, kind)
                .map(|component| BuiltinComponent::Environment(Box::new(component)))
                .ok_or(BuiltinError::Absent(kind));
        }
        if let Some(gui) = kind.gui() {
            if self.gui_components(id).is_none() {
                return Err(if self.get(id).is_none() {
                    BuiltinError::Missing
                } else {
                    BuiltinError::NotAGuiElement(kind)
                });
            }
            return self
                .remove_gui_component(id, gui)
                .map(|component| BuiltinComponent::Gui(Box::new(component)))
                .ok_or(BuiltinError::Absent(kind));
        }
        let object = self
            .get(id)
            .ok_or(BuiltinError::Missing)
            .and_then(|node| object_of(node).ok_or(BuiltinError::NotAnObject))?;
        if !object.has(kind) {
            return Err(BuiltinError::Absent(kind));
        }
        if let Some(by) = object.needed_by(kind) {
            return Err(BuiltinError::Required { kind, by });
        }
        let local = (kind == ComponentKind::RigidBody)
            .then(|| self.local_frame(id))
            .flatten();
        let revision = self.note_builtin_write(id, Some(kind));
        let node = self.node_mut(id).ok_or(BuiltinError::Missing)?;
        node.mutation_revision.set(revision);
        let InstanceComponent::Object(object) = &mut node.component else {
            return Err(BuiltinError::NotAnObject);
        };
        let taken = object.take(kind).ok_or(BuiltinError::Absent(kind))?;
        if let Some(local) = local {
            object.frame = local;
            self.log_frame_write(revision, id);
        }
        self.note_builtin_topology(id, kind);
        Ok(taken)
    }

    pub fn replace_object(
        &mut self,
        id: InstanceId,
        next: ObjectComponent,
    ) -> Result<(), BuiltinError> {
        let current = self
            .get(id)
            .ok_or(BuiltinError::Missing)
            .and_then(|node| object_of(node).ok_or(BuiltinError::NotAnObject))?
            .clone();
        for kind in ComponentKind::ALL {
            if let (Some(mine), Some(mut theirs)) = (current.get(kind), next.get(kind)) {
                let stamp = current.stamp(kind).unwrap_or(0);
                theirs.set_stamp(stamp);
                if theirs != mine {
                    self.edit_builtin(id, kind, move |object| object.insert(theirs, stamp));
                }
            }
        }
        for kind in ComponentKind::ALL {
            if !current.has(kind)
                && let Some(theirs) = next.get(kind)
            {
                self.add_builtin(id, theirs)?;
            }
        }
        for kind in ComponentKind::ALL.into_iter().rev() {
            if current.has(kind) && !next.has(kind) {
                self.remove_builtin(id, kind)?;
            }
        }
        let Some(now) = self.object(id) else {
            return Err(BuiltinError::Missing);
        };
        if now.frame != next.frame || now.scale != next.scale || now.placed != next.placed {
            let revision = self.note_builtin_write(id, None);
            if let Some(node) = self.node_mut(id) {
                node.mutation_revision.set(revision);
                if let InstanceComponent::Object(object) = &mut node.component {
                    object.frame = next.frame;
                    object.scale = next.scale;
                    object.placed = next.placed;
                }
            }
            self.mark_pose(id);
        }
        Ok(())
    }

    fn note_builtin_topology(&mut self, id: InstanceId, kind: ComponentKind) {
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.builtin_topology_revision = self.builtin_topology_revision.wrapping_add(1);
        if kind == ComponentKind::RigidBody {
            self.mark_pose(id);
            self.collision_revision = self.mutation_revision;
        }
    }

    /// Changes `id`'s Object through `edit`, journaled as a write of `kind`
    /// only: a paint edit leaves collision alone. The edit must not add or
    /// remove components or touch the frame. `None` when `id` is no Object
    /// or has no `kind`.
    pub fn edit_builtin<R>(
        &mut self,
        id: InstanceId,
        kind: ComponentKind,
        edit: impl FnOnce(&mut ObjectComponent) -> R,
    ) -> Option<R> {
        if !self.object(id)?.has(kind) {
            return None;
        }
        let follows = |object: &ObjectComponent| {
            object
                .body
                .as_deref()
                .is_some_and(|body| body.target == super::super::object::KinematicTarget::Parent)
        };
        let local = (kind == ComponentKind::RigidBody && !follows(self.object(id)?))
            .then(|| self.local_frame(id))
            .flatten();
        let revision = self.note_builtin_write(id, Some(kind));
        let node = self.node_mut(id)?;
        node.mutation_revision.set(revision);
        let InstanceComponent::Object(object) = &mut node.component else {
            return None;
        };
        let stamp = object.stamp(kind);
        let owner = object.body.as_deref().map(|body| body.network_owner);
        let result = edit(object);
        debug_assert_eq!(object.stamp(kind), stamp, "an edit kept its component");
        if let Some(body) = object.body.as_deref_mut()
            && owner.is_some_and(|owner| owner != body.network_owner)
        {
            body.authority_epoch = body.authority_epoch.wrapping_add(1);
        }
        if let Some(local) = local
            && follows(object)
            && let Some(body) = object.body.as_deref_mut()
        {
            body.parent_offset = local;
        }
        Some(result)
    }

    pub fn builtin_ids(&self, kind: ComponentKind) -> Arc<Vec<InstanceId>> {
        self.note_index_read();
        if self.builtin_index_revision.load(Ordering::Acquire) == self.builtin_topology_revision {
            return Arc::clone(&read(&self.builtin_index)[kind.index()]);
        }
        phase::note_cache_rebuild("the component index");
        let ids = self.component_ids(ComponentClass::Object);
        use rayon::prelude::*;
        type Groups = [Vec<InstanceId>; ComponentKind::COUNT];
        let collect = |chunk: &[InstanceId]| {
            let mut groups: Groups = std::array::from_fn(|_| Vec::new());
            for &id in chunk {
                if let Some(object) = self.node(id).and_then(object_of) {
                    for kind in object.kinds() {
                        groups[kind.index()].push(id);
                    }
                }
            }
            groups
        };
        let mut groups = if ids.len() <= INLINE_INDEX_LIMIT {
            collect(&ids)
        } else {
            join_index_chunks(ids.par_chunks(nodes::CHUNK).map(collect).collect())
        };
        for class in [
            ComponentClass::Environment,
            ComponentClass::Camera,
            ComponentClass::VisualEffect,
        ] {
            for &id in self.component_ids(class).iter() {
                if let Some(components) = self.environment_components(id) {
                    for kind in components.kinds() {
                        groups[kind.index()].push(id);
                    }
                }
            }
        }
        let mut index = write(&self.builtin_index);
        *index = groups.map(Arc::new);
        self.builtin_index_revision
            .store(self.builtin_topology_revision, Ordering::Release);
        Arc::clone(&index[kind.index()])
    }

    pub fn world_objects(&self) -> impl Iterator<Item = (InstanceId, &ObjectComponent)> + '_ {
        let ids = self.component_ids(ComponentClass::Object);
        (0..ids.len()).filter_map(move |index| {
            let id = ids[index];
            let object = self.object(id)?;
            object.in_world.then_some((id, object))
        })
    }

    pub fn prepare_viewport_meshes(&self) {
        use rayon::prelude::*;
        let meshes: Vec<_> = self
            .world_objects()
            .filter_map(|(_, object)| {
                let look = object.renderable.as_ref()?;
                if !look.visible || look.transparency >= 0.999 {
                    return None;
                }
                object.geometry.as_ref()?.source.mesh()
            })
            .filter(|mesh| !mesh.is_resident())
            .collect();
        if !meshes.is_empty() {
            meshes.par_iter().for_each(|mesh| {
                mesh.baked();
            });
        }
    }

    pub fn collider_box(&self, id: InstanceId) -> Option<(Pose, glam::Vec3)> {
        use crate::instance::object::ColliderSource;
        let object = self.object(id)?;
        let size = match object.collider.as_ref()?.source {
            ColliderSource::Primitive { size, .. } => size,
            ColliderSource::FromGeometry { .. } => object.geometry.as_ref()?.size,
        };
        Some((self.world_pose(id)?, size * 0.5))
    }

    pub fn owning_body(&self, id: InstanceId) -> Option<InstanceId> {
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            if self
                .object(current)
                .is_some_and(ObjectComponent::world_authoritative)
            {
                return Some(current);
            }
            cursor = self.parent_object(current);
        }
        None
    }
}

const LANES: usize = ComponentKind::COUNT + 3;
const WHOLE_LANE: usize = LANES - 2;
const ANY_LANE: usize = LANES - 1;

#[derive(Clone)]
pub(crate) struct ComponentLog {
    lanes: [Vec<(u64, InstanceId)>; LANES],
    floors: [u64; LANES],
}

impl Default for ComponentLog {
    fn default() -> Self {
        Self {
            lanes: std::array::from_fn(|_| Vec::new()),
            floors: [0; LANES],
        }
    }
}

const CAPABILITY_LOG_LIMIT: usize = 1 << 14;

const ANY_LOG_LIMIT: usize = 1 << 17;

impl ComponentLog {
    pub(crate) fn starting_at(revision: u64) -> Self {
        Self {
            lanes: std::array::from_fn(|_| Vec::new()),
            floors: [revision; LANES],
        }
    }

    fn write(&mut self, lane: usize, revision: u64, id: InstanceId) {
        let log = &mut self.lanes[lane];
        let limit = if lane == ANY_LANE {
            ANY_LOG_LIMIT
        } else {
            CAPABILITY_LOG_LIMIT
        };
        if log.len() >= limit {
            let keep = limit / 2;
            let cut = log.len() - keep;
            self.floors[lane] = log[cut - 1].0;
            log.drain(..cut);
        }
        log.push((revision, id));
    }

    fn since(&self, lane: usize, revision: u64) -> Option<impl Iterator<Item = InstanceId> + '_> {
        if revision < self.floors[lane] {
            return None;
        }
        let log = &self.lanes[lane];
        let start = log.partition_point(|(written, _)| *written <= revision);
        Some(log[start..].iter().map(|(_, id)| *id))
    }

    fn last(&self, lane: usize) -> u64 {
        self.lanes[lane]
            .last()
            .map_or(self.floors[lane], |(revision, _)| *revision)
    }

    fn since_or_whole(
        &self,
        lane: usize,
        revision: u64,
    ) -> Option<impl Iterator<Item = InstanceId> + '_> {
        let own = self.since(lane, revision)?;
        let whole = self.since(WHOLE_LANE, revision)?;
        Some(own.chain(whole))
    }

    pub(crate) fn forget(&mut self, revision: u64) {
        for lane in &mut self.lanes {
            lane.clear();
        }
        self.floors = [revision; LANES];
    }
}
