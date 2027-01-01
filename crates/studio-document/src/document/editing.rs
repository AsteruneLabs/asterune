use asterune_game_core::baked_lighting::{self, BakeOwner};

use super::*;

impl<P: Policy> Document<P> {
    pub fn rename(&mut self, id: InstanceId, name: impl Into<String>) -> Result<()> {
        let name = name.into();
        self.edit(format!("Rename to {name}"), move |arena| {
            arena.set_name(id, name).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.actions.rename_failed_error",
                        error = format!("{:?}", error)
                    )
                )
            })
        })
    }

    pub fn set_attribute(&mut self, id: InstanceId, name: &str, value: Variant) -> Result<()> {
        let label = self.set_label(name, &[id]);
        let key = format!("attribute:{name}");
        let name = name.to_owned();
        self.edit_coalesced_on(id, &key, label, move |arena| {
            arena.set_attribute(id, &name, value).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.messages.attribute_operation_failed_error",
                        error = format!("{:?}", error)
                    )
                )
            })
        })
    }

    pub fn add_attribute(&mut self, id: InstanceId, name: &str, value: Variant) -> Result<()> {
        let name = name.to_owned();
        let label = format!("Add {name}");
        self.edit(label, move |arena| {
            if arena.attribute(id, &name).is_some() {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.messages.attribute_name_already_exists",
                        name = name
                    )
                ));
            }
            arena.set_attribute(id, &name, value).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.messages.attribute_operation_failed_error",
                        error = format!("{:?}", error)
                    )
                )
            })
        })
    }

    pub fn remove_attribute(&mut self, id: InstanceId, name: &str) -> Result<()> {
        let name = name.to_owned();
        let label = format!("Remove {name}");
        self.edit(label, move |arena| {
            arena
                .set_attribute(id, &name, Variant::Nil)
                .map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.messages.attribute_operation_failed_error",
                            error = format!("{:?}", error)
                        )
                    )
                })
        })
    }

    pub fn set_baked_lighting(&mut self, bakes: Vec<(BakeOwner, String)>) -> Result<usize> {
        let label = if bakes.iter().all(|(_, content)| content.is_empty()) {
            "Clear Baked Lighting"
        } else {
            "Bake Lighting"
        };
        self.edit(label, move |arena| {
            let mut count = 0;
            for ((id, kind), content) in bakes {
                if arena.is_object(id) {
                    let set = arena.edit_builtin(id, kind, |object| {
                        baked_lighting::set_object_bake(object, kind, content)
                    });
                    count += usize::from(set == Some(true));
                    continue;
                }
                let Some(node) = arena.get_mut(id) else {
                    continue;
                };
                match &mut node.component {
                    InstanceComponent::Environment(environment) => {
                        let Some(component) = environment.components.get_mut(
                            asterune_game_core::instance::object::ComponentKind::Lightmaps,
                        ) else {
                            continue;
                        };
                        let asterune_game_core::instance::Environment::Lightmaps(lightmaps) =
                            &mut component.value
                        else {
                            continue;
                        };
                        lightmaps.baked_lighting = content;
                    }
                    _ => continue,
                }
                count += 1;
            }
            if count == 0 {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.messages.baked_light_probe_volumes_no_longer_exist"
                    )
                ));
            }
            Ok(count)
        })
    }

    pub fn set_archivable(&mut self, id: InstanceId, archivable: bool) -> Result<()> {
        self.edit("Set Archivable", move |arena| {
            let node = arena.get_mut(id).ok_or_else(|| {
                anyhow!("{}", tr!(P, "document.labels.instance_no_longer_exists"))
            })?;
            node.archivable = archivable;
            Ok(())
        })
    }

    pub fn reparent(&mut self, id: InstanceId, parent: Option<InstanceId>) -> Result<()> {
        if let Some(parent) = parent {
            let verdict = match (self.arena().get(id), self.arena().get(parent)) {
                (Some(child), Some(parent)) => {
                    api::must_parent(child.class.name(), parent.class.name())
                }
                _ => {
                    return Err(anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.errors.failed_reparent_instance_no_longer_exists"
                        )
                    ));
                }
            };
            if !verdict.is_allowed() {
                return Err(anyhow!("{}", insert::reason::<P>(verdict)));
            }
        }
        self.edit("Reparent", move |arena| {
            arena.set_parent(id, parent).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.errors.failed_reparent_error",
                        error = format!("{:?}", error)
                    )
                )
            })
        })
    }

    pub fn delete(&mut self, ids: impl IntoIterator<Item = InstanceId>) -> Result<()> {
        let ids: Vec<_> = ids.into_iter().collect();
        if ids.contains(&self.root) {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.errors.cannot_delete_data_model_root")
            ));
        }
        self.edit(
            if ids.len() == 1 {
                "Delete Instance"
            } else {
                "Delete Instances"
            },
            move |arena| {
                let mut destroyed = BTreeSet::new();
                for id in &ids {
                    if arena.get(*id).is_some() {
                        destroyed.insert(*id);
                        destroyed.extend(arena.descendants(*id));
                    }
                }
                for id in ids {
                    if arena.get(id).is_some() {
                        arena.destroy(id).map_err(|error| {
                            anyhow!(
                                "{}",
                                tr!(
                                    P,
                                    "document.actions.delete_failed_error",
                                    error = format!("{:?}", error)
                                )
                            )
                        })?;
                    }
                }
                clear_supported_references_to(arena, &destroyed);
                Ok(())
            },
        )
    }

    pub fn duplicate(&mut self, id: InstanceId) -> Result<InstanceId> {
        let (parent, source_name) = self.clonable(id)?;
        self.edit(format!("Duplicate {source_name}"), move |arena| {
            let clone = clone_subtree_remapped::<P>(arena, id)?;
            if let Some(parent) = parent {
                arena.set_parent(clone, Some(parent)).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.errors.failed_parent_duplicate_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
            }
            let name = unique_copy_name(arena, parent, &source_name);
            arena.set_name(clone, name).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.errors.failed_name_duplicate_error",
                        error = format!("{:?}", error)
                    )
                )
            })?;
            Ok(clone)
        })
    }

    pub fn insert_copy(&mut self, id: InstanceId, parent: InstanceId) -> Result<InstanceId> {
        let (_, source_name) = self.clonable(id)?;
        if id == parent || self.arena.descendants(id).contains(&parent) {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.errors.cannot_place_copy_inside_source")
            ));
        }
        self.edit(format!("Insert {source_name}"), move |arena| {
            let clone = clone_subtree_remapped::<P>(arena, id)?;
            arena
                .set_parent(clone, Some(parent))
                .map_err(parent_inserted_error::<P>)?;
            name_inserted::<P>(arena, parent, clone, &source_name)?;
            Ok(clone)
        })
    }

    pub(super) fn clonable(&self, id: InstanceId) -> Result<(Option<InstanceId>, String)> {
        let node = self
            .arena
            .get(id)
            .ok_or_else(|| anyhow!("{}", tr!(P, "document.labels.instance_no_longer_exists")))?;
        if id == self.root {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.errors.cannot_duplicate_data_model_root")
            ));
        }
        let registry = ReflectionRegistry::standard();
        if registry
            .class(node.class.name())
            .is_some_and(|class| class.service)
        {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.errors.cannot_duplicate_engine_services")
            ));
        }
        Ok((node.parent, node.name.clone()))
    }

    pub fn begin_transform(&mut self, label: &str) {
        self.batch_serial += 1;
        self.transform_gesture =
            Some((format!("transform:{}", self.batch_serial), label.to_owned()));
    }

    pub fn end_transform(&mut self) {
        self.transform_gesture = None;
    }

    pub fn transform(
        &mut self,
        property: TransformProperty,
        edits: &[(InstanceId, [f32; 3])],
    ) -> Result<()> {
        self.settle_preview()?;
        for (_, value) in edits {
            for axis in value {
                if !axis.is_finite() {
                    return Err(anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.errors.property_must_finite",
                            property = property.label()
                        )
                    ));
                }
            }
            if matches!(property, TransformProperty::Size) && value.iter().any(|axis| *axis <= 0.0)
            {
                return Err(anyhow!(
                    "{}",
                    tr!(P, "document.errors.size_axes_must_greater_than_zero")
                ));
            }
        }
        let edits: BTreeMap<_, _> = edits.iter().copied().collect();
        let mut before = Vec::new();
        let mut after = Vec::new();
        let mut writes = Vec::new();
        let mut needs_snapshot = self.batch.is_some();
        let turned = |value: &[f32; 3]| {
            glam::Quat::from_euler(
                glam::EulerRot::XYZ,
                value[0].to_radians(),
                value[1].to_radians(),
                value[2].to_radians(),
            )
        };
        let mut moved_to: BTreeMap<InstanceId, (instance::object::Pose, instance::object::Pose)> =
            BTreeMap::new();
        if !matches!(property, TransformProperty::Size) {
            for (&id, value) in &edits {
                let Some(world) = self.arena.world_pose(id) else {
                    continue;
                };
                let mut moved = world;
                match property {
                    TransformProperty::Position => moved.position = (*value).into(),
                    TransformProperty::Rotation => moved.rotation = turned(value),
                    TransformProperty::Size => {}
                }
                moved_to.insert(id, (moved, moved.mul(world.inverse())));
            }
        }
        let arena = &self.arena;
        let delta_above = |id: InstanceId| -> Option<instance::object::Pose> {
            let mut cursor = arena.get(id).and_then(|node| node.parent);
            while let Some(current) = cursor {
                if let Some((_, delta)) = moved_to.get(&current) {
                    return Some(*delta);
                }
                cursor = arena.get(current).and_then(|node| node.parent);
            }
            None
        };
        let mut carried: BTreeMap<InstanceId, instance::object::Pose> = BTreeMap::new();
        for &id in moved_to.keys() {
            for below in self.arena.descendants(id) {
                if !edits.contains_key(&below)
                    && self
                        .arena
                        .object(below)
                        .is_some_and(|object| object.world_authoritative())
                    && let Some(delta) = delta_above(below)
                {
                    carried.insert(below, delta);
                }
            }
        }
        for node in self.arena.iter() {
            let Some(value) = edits.get(&node.id) else {
                continue;
            };
            let Some(origin) = TransformPose::read_node(&node.component) else {
                continue;
            };
            let pose = match origin.clone() {
                TransformPose::Object {
                    frame,
                    mut size,
                    mut collider_size,
                } => {
                    let frame = match moved_to.get(&node.id) {
                        Some((moved, _)) => {
                            let body = matches!(&node.component, InstanceComponent::Object(object) if object.world_authoritative());
                            if body {
                                *moved
                            } else {
                                let parent = self.arena.parent_world(node.id);
                                let parent =
                                    delta_above(node.id).map_or(parent, |delta| delta.mul(parent));
                                parent.relative(*moved)
                            }
                        }
                        None => {
                            if size.is_some() {
                                size = Some((*value).into());
                            } else if collider_size.is_some() {
                                collider_size = Some((*value).into());
                            } else {
                                continue;
                            }
                            frame
                        }
                    };
                    TransformPose::Object {
                        frame,
                        size,
                        collider_size,
                    }
                }
                TransformPose::Placed(_) => {
                    let Some(mut world) = placement::world_placement(&self.arena, node.id) else {
                        continue;
                    };
                    match property {
                        TransformProperty::Position => world.position = (*value).into(),
                        TransformProperty::Rotation => world.rotation = turned(value),
                        TransformProperty::Size if world.size.is_none() => continue,
                        TransformProperty::Size => world.size = Some((*value).into()),
                    }
                    TransformPose::Placed(placement::stored_from_world(
                        &self.arena,
                        node.id,
                        &world,
                    ))
                }
            };
            needs_snapshot |= !node.archivable;
            before.push((node.id, origin));
            after.push((node.id, pose.clone()));
            writes.push((node.id, pose));
        }
        for (id, delta) in carried {
            let Some(node) = self.arena.get(id) else {
                continue;
            };
            let Some(origin) = TransformPose::read_node(&node.component) else {
                continue;
            };
            let TransformPose::Object {
                frame,
                size,
                collider_size,
            } = origin.clone()
            else {
                continue;
            };
            let pose = TransformPose::Object {
                frame: delta.mul(frame),
                size,
                collider_size,
            };
            needs_snapshot |= !node.archivable;
            before.push((id, origin));
            after.push((id, pose.clone()));
            writes.push((id, pose));
        }
        let wanted: std::collections::HashSet<InstanceId> =
            before.iter().map(|(id, _)| *id).collect();
        let mut references: std::collections::HashMap<InstanceId, usize> =
            std::collections::HashMap::with_capacity(wanted.len());
        let mut reference = 0;
        for node in self.arena.iter() {
            if references.len() == wanted.len() {
                break;
            }
            if wanted.contains(&node.id) {
                references.insert(node.id, reference);
            }
            if node.archivable {
                reference += 1;
            }
        }
        let order = |list: Vec<(InstanceId, TransformPose)>| -> Vec<(usize, TransformPose)> {
            let mut ordered: Vec<(usize, TransformPose)> = list
                .into_iter()
                .map(|(id, pose)| (references[&id], pose))
                .collect();
            ordered.sort_by_key(|(reference, _)| *reference);
            ordered
        };
        let before = order(before);
        let after = order(after);
        if before == after {
            return Ok(());
        }
        let moved: Vec<InstanceId> = writes.iter().map(|(id, _)| *id).collect();
        let apply = |arena: &mut InstanceArena| {
            for (id, pose) in writes {
                if let Some(node) = arena.get_mut(id) {
                    pose.write(&mut node.component);
                }
            }
            Ok(())
        };
        if needs_snapshot || self.collaborate.is_some() {
            return self.edit_coalesced(property.label(), apply);
        }
        apply(&mut self.arena)?;
        self.sync_ground();
        self.arena.drain_events();
        self.snapshot = None;
        let (key, label) = self
            .transform_gesture
            .clone()
            .unwrap_or_else(|| (property.label().into(), property.label().into()));
        let what: &[&str] = match property {
            TransformProperty::Position => &["Position", "Transform"],
            TransformProperty::Rotation => &["Rotation", "Orientation", "Transform"],
            TransformProperty::Size => &["Size", "Geometry.Size"],
        };
        let mut changes = changes::ChangeSet::touched(&self.arena, &moved, what);
        self.settle_changes(&mut changes, BTreeSet::new());
        self.record_edit(
            label,
            Some(key),
            HistoryState::Transforms(before),
            HistoryState::Transforms(after),
            changes,
            Default::default(),
        );
        Ok(())
    }

    pub fn can_paste(&self) -> bool {
        !self.clipboard.is_empty() || !self.component_clipboard.is_empty()
    }

    pub fn copy(&mut self, ids: impl IntoIterator<Item = InstanceId>) -> Result<usize> {
        self.component_clipboard.clear();
        self.component_clipboard_revision += 1;
        let ids = self.copyable(ids, "copied")?;
        self.clipboard = ids
            .iter()
            .map(|id| save_astx_subtree(&self.arena, *id))
            .collect::<std::result::Result<_, _>>()
            .with_context(|| tr!(P, "document.labels.selection_exceeds_copy_size_limit"))?;
        Ok(self.clipboard.len())
    }

    pub fn cut(&mut self, ids: impl IntoIterator<Item = InstanceId>) -> Result<usize> {
        self.component_clipboard.clear();
        self.component_clipboard_revision += 1;
        let ids = self.copyable(ids, "cut")?;
        self.clipboard = ids
            .iter()
            .map(|id| save_astx_subtree(&self.arena, *id))
            .collect::<std::result::Result<_, _>>()
            .with_context(|| tr!(P, "document.labels.selection_exceeds_cut_size_limit"))?;
        let taken = self.clipboard.len();
        self.delete(ids)?;
        Ok(taken)
    }

    pub fn paste(&mut self, parent: Option<InstanceId>) -> Result<Vec<InstanceId>> {
        if self.clipboard.is_empty() {
            return Err(anyhow!("{}", tr!(P, "document.labels.clipboard_empty")));
        }
        let parent = parent.unwrap_or(self.root);
        if self.arena.get(parent).is_none() {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.actions.paste_target_no_longer_exists")
            ));
        }
        let blobs = self.clipboard.clone();
        let label = if blobs.len() == 1 {
            "Paste".to_owned()
        } else {
            format!("Paste {} Instances", blobs.len())
        };
        let pasted =
            self.edit(label, move |arena| {
                let mut pasted = Vec::with_capacity(blobs.len());
                for blob in &blobs {
                    let source = load_astx(blob).map_err(|error| anyhow!(error))?;
                    let roots: Vec<InstanceId> = source
                        .iter()
                        .filter(|node| node.parent.is_none())
                        .map(|node| node.id)
                        .collect();
                    for root in roots {
                        pasted.push(arena.graft_subtree(&source, root, parent).map_err(
                            |error| {
                                anyhow!(
                                    "{}",
                                    tr!(
                                        P,
                                        "document.actions.paste_failed_error",
                                        error = format!("{:?}", error)
                                    )
                                )
                            },
                        )?);
                    }
                }
                if pasted.is_empty() {
                    return Err(anyhow!(
                        "{}",
                        tr!(P, "document.labels.no_compatible_clipboard_content")
                    ));
                }
                Ok(pasted)
            })?;
        self.set_selection(pasted.iter().copied());
        Ok(pasted)
    }

    pub fn group(&mut self, ids: impl IntoIterator<Item = InstanceId>) -> Result<InstanceId> {
        let ids = self.copyable(ids, "grouped")?;
        let parent = self
            .arena
            .get(ids[0])
            .and_then(|node| node.parent)
            .unwrap_or(self.root);
        self.edit("Group", move |arena| {
            let instances = std::mem::take(arena);
            let mut world = World::from_instance_arena(RuntimeContext::Studio, instances)
                .with_context(|| tr!(P, "common.labels.failed_open_edit_world"))?;
            let centre = {
                let arena = world.instances();
                let mut low = glam::Vec3::splat(f32::INFINITY);
                let mut high = glam::Vec3::splat(f32::NEG_INFINITY);
                for id in &ids {
                    if let Some((centre, size)) = arena.object_bounds(*id) {
                        low = low.min(centre - size * 0.5);
                        high = high.max(centre + size * 0.5);
                    }
                }
                if low.is_finite() && high.is_finite() {
                    (low + high) * 0.5
                } else {
                    glam::Vec3::ZERO
                }
            };
            let model = world.instances_mut().allocate(
                ClassId::Object,
                "Object",
                InstanceComponent::Object(instance::object::ObjectComponent::at(
                    instance::object::Pose::at(centre),
                )),
            );
            if !world.set_instance_parent(model, Some(parent)) {
                *arena = world.data_model.instances;
                return Err(anyhow!(
                    "{}",
                    tr!(P, "document.messages.no_valid_parent_group")
                ));
            }
            let held: Vec<(InstanceId, instance::object::Pose)> = {
                let arena = world.instances();
                let mut held = Vec::new();
                let mut stack: Vec<InstanceId> = ids.clone();
                while let Some(each) = stack.pop() {
                    if arena.is_object(each) {
                        if let Some(pose) = arena.world_pose(each) {
                            held.push((each, pose));
                        }
                    } else {
                        stack.extend(arena.child_ids(each));
                    }
                }
                held
            };
            for id in &ids {
                if !world.set_instance_parent(*id, Some(model)) {
                    *arena = world.data_model.instances;
                    return Err(anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.errors.selection_contains_instance_cannot_moved"
                        )
                    ));
                }
            }
            for (id, pose) in held {
                world.instances_mut().set_world_frame(id, pose);
            }
            *arena = world.data_model.instances;
            Ok(model)
        })
        .inspect(|model| self.set_selection([*model]))
    }

    pub fn ungroup(
        &mut self,
        ids: impl IntoIterator<Item = InstanceId>,
    ) -> Result<Vec<InstanceId>> {
        let ids = self.copyable(ids, "ungrouped")?;
        if !ids.iter().any(|id| !self.arena.child_ids(*id).is_empty()) {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.labels.no_selected_groups_ungroup")
            ));
        }
        let root = self.root;
        let freed = self.edit("Ungroup", move |arena| {
            let mut freed = Vec::new();
            for id in ids {
                let Some(parent) = arena.get(id).map(|node| node.parent.unwrap_or(root)) else {
                    continue;
                };
                for child in arena.children(id) {
                    arena.set_parent(child, Some(parent)).map_err(|error| {
                        anyhow!(
                            "{}",
                            tr!(
                                P,
                                "document.actions.ungroup_failed_error",
                                error = format!("{:?}", error)
                            )
                        )
                    })?;
                    freed.push(child);
                }
                arena.destroy(id).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.actions.ungroup_failed_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
            }
            Ok(freed)
        })?;
        self.set_selection(freed.iter().copied());
        Ok(freed)
    }

    pub fn set_physics(
        &mut self,
        ids: impl IntoIterator<Item = InstanceId>,
        mode: Option<PhysicsMode>,
    ) -> Result<PhysicsMode> {
        use instance::object::{BodyMode, BuiltinComponent, ComponentKind, RigidBody};
        let things: Vec<InstanceId> = ids
            .into_iter()
            .filter(|id| {
                self.arena
                    .object(*id)
                    .is_some_and(|object| object.geometry.is_some() || object.collider.is_some())
            })
            .collect();
        let Some(first) = things.first().copied() else {
            return Err(anyhow!("{}", tr!(P, "document.labels.no_shaped_selection")));
        };
        let mode = mode.unwrap_or_else(|| {
            if self
                .arena
                .object(first)
                .is_some_and(|object| object.body.is_some())
            {
                PhysicsMode::Static
            } else {
                PhysicsMode::Dynamic
            }
        });
        self.edit(mode.label(), move |arena| {
            for id in things {
                let body = arena
                    .object(id)
                    .and_then(|object| object.body.as_deref().map(|body| body.mode));
                match (mode, body) {
                    (PhysicsMode::Static, Some(_)) => {
                        arena
                            .remove_builtin(id, ComponentKind::RigidBody)
                            .map_err(|error| anyhow!("{error}"))?;
                    }
                    (PhysicsMode::Static, None) => {}
                    (_, None) => {
                        let body = RigidBody {
                            mode: if mode == PhysicsMode::Kinematic {
                                BodyMode::Kinematic
                            } else {
                                BodyMode::Dynamic
                            },
                            ..RigidBody::default()
                        };
                        arena
                            .add_builtin(id, BuiltinComponent::RigidBody(Box::new(body)))
                            .map_err(|error| anyhow!("{error}"))?;
                    }
                    (_, Some(current)) => {
                        let wanted = if mode == PhysicsMode::Kinematic {
                            BodyMode::Kinematic
                        } else {
                            BodyMode::Dynamic
                        };
                        if current != wanted {
                            arena.edit_builtin(id, ComponentKind::RigidBody, |object| {
                                if let Some(body) = object.body.as_deref_mut() {
                                    body.mode = wanted;
                                }
                            });
                        }
                    }
                }
            }
            Ok(())
        })?;
        Ok(mode)
    }

    pub fn add_builtin(
        &mut self,
        ids: impl IntoIterator<Item = InstanceId>,
        kind: instance::object::ComponentKind,
    ) -> Result<()> {
        let ids: Vec<InstanceId> = ids.into_iter().collect();
        self.add_components(&ids, kind.name()).map(|_| ())
    }

    pub fn remove_builtin(
        &mut self,
        ids: impl IntoIterator<Item = InstanceId>,
        kind: instance::object::ComponentKind,
    ) -> Result<()> {
        let ids: Vec<InstanceId> = ids.into_iter().collect();
        self.remove_components(&ids, kind.name(), false).map(|_| ())
    }

    pub fn set_locked(
        &mut self,
        ids: impl IntoIterator<Item = InstanceId>,
        locked: Option<bool>,
    ) -> Result<bool> {
        let ids: Vec<InstanceId> = ids
            .into_iter()
            .filter(|id| *id != self.root && self.arena.get(*id).is_some())
            .collect();
        let Some(first) = ids.first().copied() else {
            return Err(anyhow!("{}", tr!(P, "common.labels.no_selection_label")));
        };
        let value =
            locked.unwrap_or_else(|| !self.arena.get(first).is_some_and(|node| node.editor_locked));
        self.edit(if value { "Lock" } else { "Unlock" }, move |arena| {
            for id in ids {
                arena.set_editor_locked(id, value).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.actions.lock_failed_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
            }
            Ok(())
        })?;
        Ok(value)
    }

    pub fn is_locked(&self, id: InstanceId) -> bool {
        self.arena.get(id).is_some_and(|node| node.editor_locked)
    }

    pub(super) fn copyable(
        &self,
        ids: impl IntoIterator<Item = InstanceId>,
        verb: &str,
    ) -> Result<Vec<InstanceId>> {
        let registry = ReflectionRegistry::standard();
        let mut chosen = Vec::new();
        for id in ids {
            let node = self.arena.get(id).ok_or_else(|| {
                anyhow!("{}", tr!(P, "document.labels.instance_no_longer_exists"))
            })?;
            if id == self.root {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.errors.data_model_root_cannot_verb",
                        verb = verb
                    )
                ));
            }
            if registry
                .class(node.class.name())
                .is_some_and(|class| class.service)
            {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.errors.engine_services_cannot_verb",
                        verb = verb
                    )
                ));
            }
            chosen.push(id);
        }
        if chosen.is_empty() {
            return Err(anyhow!("{}", tr!(P, "common.labels.no_selection_label")));
        }
        let all = chosen.clone();
        chosen.retain(|id| {
            !all.iter()
                .any(|other| other != id && self.arena.is_descendant_of(*id, *other))
        });
        Ok(chosen)
    }

    pub fn drop_to_floor(&mut self, ids: &[InstanceId]) -> Result<usize> {
        let roots = self.independent(ids);
        if roots.is_empty() {
            return Err(anyhow!("{}", tr!(P, "common.labels.no_selection_label")));
        }
        let mut dropped = 0usize;
        self.batched("Drop to Floor", |document| {
            for root in roots {
                let shaped = document.parts_under(root);
                if shaped.is_empty() {
                    continue;
                }
                let Some((minimum, maximum)) = document.parts_bounds(&shaped) else {
                    continue;
                };
                let rest = document.floor_under(&shaped, minimum, maximum);
                let drop = minimum.y - rest;
                if drop.abs() < 1e-4 {
                    continue;
                }
                let movers: Vec<InstanceId> = if document.arena.is_object(root) {
                    vec![root]
                } else {
                    document
                        .arena
                        .descendants(root)
                        .into_iter()
                        .filter(|id| {
                            document.arena.is_object(*id)
                                && document.arena.parent_object(*id).is_none_or(|parent| {
                                    !document.arena.is_descendant_of(parent, root)
                                })
                        })
                        .collect()
                };
                let edits: Vec<(InstanceId, [f32; 3])> = movers
                    .iter()
                    .filter_map(|id| {
                        let at = document.arena.world_pose(*id)?.position;
                        Some((*id, [at.x, at.y - drop, at.z]))
                    })
                    .collect();
                if document
                    .transform(TransformProperty::Position, &edits)
                    .is_ok()
                {
                    dropped += edits.len();
                }
            }
        });
        if dropped == 0 {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.messages.no_valid_drop_surface_selection")
            ));
        }
        Ok(dropped)
    }

    pub(super) fn independent(&self, ids: &[InstanceId]) -> Vec<InstanceId> {
        ids.iter()
            .copied()
            .filter(|id| self.arena.get(*id).is_some())
            .filter(|id| {
                !ids.iter()
                    .any(|other| other != id && self.arena.is_descendant_of(*id, *other))
            })
            .collect()
    }

    pub(super) fn parts_under(&self, id: InstanceId) -> Vec<InstanceId> {
        let is_part = |id: InstanceId| {
            self.arena
                .object(id)
                .is_some_and(|object| object.geometry.is_some() || object.collider.is_some())
        };
        std::iter::once(id)
            .chain(self.arena.descendants(id))
            .filter(|child| is_part(*child))
            .collect()
    }

    pub(super) fn parts_bounds(&self, ids: &[InstanceId]) -> Option<(glam::Vec3, glam::Vec3)> {
        let mut minimum = glam::Vec3::splat(f32::INFINITY);
        let mut maximum = glam::Vec3::splat(f32::NEG_INFINITY);
        for id in ids {
            let Some((low, high)) = self.shaped_bounds(*id) else {
                continue;
            };
            minimum = minimum.min(low);
            maximum = maximum.max(high);
        }
        (minimum.is_finite() && maximum.is_finite()).then_some((minimum, maximum))
    }

    pub(super) fn shaped_bounds(&self, id: InstanceId) -> Option<(glam::Vec3, glam::Vec3)> {
        let object = self.arena.object(id)?;
        if !object.in_world || (object.geometry.is_none() && object.collider.is_none()) {
            return None;
        }
        let pose = self.arena.world_pose(id)?;
        let bounds = asterune_game_core::world::collision_bounds_of(pose, object.size());
        Some((bounds.min, bounds.max))
    }

    pub(super) fn floor_under(
        &self,
        movers: &[InstanceId],
        minimum: glam::Vec3,
        maximum: glam::Vec3,
    ) -> f32 {
        const SLACK: f32 = 0.001;
        let mut rest = 0.0f32;
        for node in self.arena.iter() {
            if movers.contains(&node.id) {
                continue;
            }
            let Some((low, high)) = self.shaped_bounds(node.id) else {
                continue;
            };
            if high.x <= minimum.x
                || low.x >= maximum.x
                || high.z <= minimum.z
                || low.z >= maximum.z
            {
                continue;
            }
            if high.y <= minimum.y + SLACK && high.y > rest {
                rest = high.y;
            }
        }
        rest
    }

    pub fn insert_object(
        &mut self,
        preset: instance::object::Recipe,
        parent: Option<InstanceId>,
    ) -> Result<InstanceId> {
        self.insert_object_at(preset, parent, None)
    }

    pub fn insert_object_at(
        &mut self,
        preset: instance::object::Recipe,
        parent: Option<InstanceId>,
        rest: Option<&dyn Fn(glam::Vec3) -> glam::Vec3>,
    ) -> Result<InstanceId> {
        self.insert_instance_shaped(preset.class(), Some(preset), parent, rest)
    }

    pub fn insert_instance(
        &mut self,
        class: ClassId,
        parent: Option<InstanceId>,
    ) -> Result<InstanceId> {
        self.insert_instance_shaped(class, None, parent, None)
    }

    pub(super) fn insert_instance_shaped(
        &mut self,
        class: ClassId,
        preset: Option<instance::object::Recipe>,
        parent: Option<InstanceId>,
        rest: Option<&dyn Fn(glam::Vec3) -> glam::Vec3>,
    ) -> Result<InstanceId> {
        let registry = ReflectionRegistry::standard();
        let descriptor = registry.class(class.name()).ok_or_else(|| {
            anyhow!(
                "{}",
                tr!(
                    P,
                    "document.errors.class_not_reflected_engine",
                    class = class.name()
                )
            )
        })?;
        if !descriptor.creatable {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "document.errors.class_not_creatable_engine_class",
                    class = class.name()
                )
            ));
        }
        let scene = self.scene_root();
        self.edit(format!("Insert {}", class.name()), move |arena| {
            let instances = std::mem::take(arena);
            let mut world = World::from_instance_arena(RuntimeContext::Studio, instances)
                .with_context(|| tr!(P, "common.labels.failed_open_edit_world"))?;
            let id = match (class, preset) {
                (_, Some(recipe)) => {
                    world
                        .instances_mut()
                        .allocate(recipe.class(), recipe.key(), recipe.component())
                }
                (ClassId::Object, None) => {
                    let recipe = instance::object::Recipe::Empty;
                    world.instances_mut().allocate(
                        ClassId::Object,
                        recipe.key(),
                        recipe.component(),
                    )
                }
                _ => world.create_instance(class).ok_or_else(|| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.messages.class_no_engine_constructor",
                            class = class.name()
                        )
                    )
                })?,
            };
            let parent = parent
                .or_else(|| insert::destination_in_scene(world.instances(), class, None, scene))
                .unwrap_or_else(|| world.world_root_id());
            let verdict = insert::verdict(world.instances(), class, parent);
            if !verdict.is_allowed() {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.errors.cannot_insert_class_reason",
                        class = class.name(),
                        reason = insert::reason::<P>(verdict)
                    )
                ));
            }
            if let Err(refusal) = world.try_set_instance_parent(id, Some(parent)) {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.errors.cannot_insert_class_reason",
                        class = class.name(),
                        reason = insert::parent_refusal::<P>(refusal)
                    )
                ));
            }
            if let Some(rest) = rest
                && let Some(size) = world.object(id).map(|object| object.size())
            {
                let position = rest(size);
                validate_vec3::<P>(position.to_array(), "Position")?;
                let mut at = world.world_pose(id).unwrap_or_default();
                at.position = position;
                world.instances_mut().set_world_frame(id, at);
            }
            *arena = world.data_model.instances;
            Ok(id)
        })
    }

    pub fn new_material_variant(&mut self, part: InstanceId) -> Result<InstanceId> {
        let look = self
            .arena
            .object(part)
            .and_then(|object| object.renderable.as_ref());
        let (material, set) = match look {
            Some(look) => (look.material, look.material_asset().to_owned()),
            None => {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.messages.material_variant_applies_only_renderables"
                    )
                ));
            }
        };
        let base = MATERIALS
            .get(usize::from(material))
            .map_or("Plastic", |(name, _)| *name);
        let taken: BTreeSet<String> = self
            .arena
            .iter()
            .filter(|node| node.class == ClassId::MaterialVariant)
            .map(|node| node.name.clone())
            .collect();
        let name = std::iter::once(format!("{base} Variant"))
            .chain((2..).map(|index| format!("{base} Variant {index}")))
            .find(|candidate| !taken.contains(candidate))
            .expect("an unbounded list of names has a free one");
        let id = self.edit(format!("New {name}"), |arena| {
            let service = arena
                .iter()
                .find(|node| node.class == ClassId::Materials)
                .map(|node| node.id)
                .ok_or_else(|| {
                    anyhow!("{}", tr!(P, "document.labels.place_no_material_service"))
                })?;
            let variant = InstanceBuilder::new(
                ClassId::MaterialVariant,
                &name,
                InstanceComponent::MaterialVariant(MaterialVariantComponent {
                    base_material: material,
                    material_asset: set,
                    ..Default::default()
                }),
            )
            .parent(service)
            .build(arena);
            arena.edit_builtin(
                part,
                instance::object::ComponentKind::Renderable,
                |object| {
                    if let Some(look) = object.renderable.as_mut() {
                        look.material_variant = instance::object::optional_text(&name);
                    }
                },
            );
            Ok(variant)
        })?;
        self.set_selection([id]);
        Ok(id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicsMode {
    Static,
    Dynamic,
    Kinematic,
}

impl PhysicsMode {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "Static" | "static" => Some(Self::Static),
            "Dynamic" | "dynamic" => Some(Self::Dynamic),
            "Kinematic" | "kinematic" => Some(Self::Kinematic),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Static => "Static",
            Self::Dynamic => "Dynamic",
            Self::Kinematic => "Kinematic",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Static => "Make static",
            Self::Dynamic => "Make dynamic",
            Self::Kinematic => "Make kinematic",
        }
    }
}
