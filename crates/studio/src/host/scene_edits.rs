use std::sync::Arc;

use asterune_game_core::Payload;
use asterune_game_core::instance::InstanceId;
use asterune_game_core::layout;
use asterune_game_core::reflection::{self, Variant};
use asterune_game_core::scene::{self, SceneTemplate};
use serde_json::{Value, json};

use super::StudioHost;
use crate::i18n::tr;

struct InInstance {
    template: Arc<SceneTemplate>,
    source_node: Option<InstanceId>,
}

fn same(a: &Variant, b: &Variant) -> bool {
    match (a, b) {
        (Variant::Instance(_), Variant::Instance(_)) => true,
        _ => a == b,
    }
}

fn differing(
    arena: &asterune_game_core::instance::InstanceArena,
    id: InstanceId,
    source_arena: &asterune_game_core::instance::InstanceArena,
    source: InstanceId,
) -> impl Iterator<Item = &'static str> {
    let theirs = reflection::slots(source_arena, source);
    reflection::slots(arena, id)
        .into_iter()
        .filter(move |slot| {
            theirs
                .iter()
                .find(|their| their.name == slot.name)
                .is_none_or(|their| !same(&their.value, &slot.value))
        })
        .map(|slot| slot.name)
}

pub(super) fn overridden_properties(
    project: &crate::StudioProject,
    id: InstanceId,
) -> Option<std::collections::BTreeSet<&'static str>> {
    let arena = project.document().arena();
    let instance = scene::outermost_instance(arena, id)?;
    let link = arena.get(instance)?.scene.as_deref()?;
    let template = project.files()?.templates.get(&link.source)?;
    let instance_uid = arena.unique_id(instance)?;
    let uid = arena.unique_id(id)?;
    let source_uid = if uid == instance_uid {
        template.root_uid()
    } else {
        scene::source_id(instance_uid, uid)
    };
    let source = template.node(source_uid)?;
    Some(differing(arena, id, &template.arena, source).collect())
}

pub(super) fn added_by_instance(project: &crate::StudioProject, id: InstanceId) -> bool {
    let arena = project.document().arena();
    let Some(instance) = scene::outermost_instance(arena, id) else {
        return false;
    };
    if instance == id {
        return false;
    }
    let Some(template) = arena
        .get(instance)
        .and_then(|node| node.scene.as_deref())
        .and_then(|link| project.files()?.templates.get(&link.source))
    else {
        return false;
    };
    match (arena.unique_id(instance), arena.unique_id(id)) {
        (Some(instance_uid), Some(uid)) => !template.contains(scene::source_id(instance_uid, uid)),
        _ => false,
    }
}

pub(super) fn mark_overrides(
    groups: &mut Value,
    overridden: &std::collections::BTreeSet<&'static str>,
) {
    let Some(groups) = groups.as_array_mut() else {
        return;
    };
    for group in groups {
        let Some(rows) = group.get_mut("properties").and_then(Value::as_array_mut) else {
            continue;
        };
        for row in rows {
            let Some(name) = row.get("name").and_then(Value::as_str) else {
                continue;
            };
            let property = name.split('/').next().unwrap_or(name);
            if overridden.contains(property) {
                row["overridden"] = Value::Bool(true);
            }
        }
    }
}

fn scene_files_stamp(project: &std::path::Path) -> u64 {
    use std::hash::{Hash, Hasher};
    fn walk(path: &std::path::Path, hasher: &mut std::collections::hash_map::DefaultHasher) {
        let Ok(entries) = asterune_platform::fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                walk(&path, hasher);
            } else {
                path.hash(hasher);
                meta.len().hash(hasher);
                meta.modified().ok().hash(hasher);
            }
        }
    }
    let scenes = project.join(scene::SCENES_DIRECTORY);
    let mut entries: Vec<std::path::PathBuf> = asterune_platform::fs::read_dir(&scenes)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    entries.sort();
    let stamp = |path: &std::path::PathBuf| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut hasher);
        match asterune_platform::fs::metadata(path) {
            Ok(meta) if meta.is_dir() => walk(path, &mut hasher),
            Ok(meta) => {
                meta.len().hash(&mut hasher);
                meta.modified().ok().hash(&mut hasher);
            }
            Err(_) => {}
        }
        hasher.finish()
    };
    let threads = asterune_platform::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, 8);
    let chunk = entries.len().div_ceil(threads).max(1);
    let stamps: Vec<u64> = asterune_platform::thread::scope(|scope| {
        let walks: Vec<_> = entries
            .chunks(chunk)
            .map(|paths| {
                let walk = move || paths.iter().map(stamp).collect::<Vec<u64>>();
                asterune_platform::thread::Builder::new()
                    .spawn_scoped(scope, walk)
                    .map_err(|_| paths)
            })
            .collect();
        walks
            .into_iter()
            .flat_map(|walk| match walk {
                Ok(walk) => walk.join().unwrap_or_default(),
                Err(paths) => paths.iter().map(stamp).collect(),
            })
            .collect()
    });
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    stamps.hash(&mut hasher);
    hasher.finish()
}

pub(super) type SceneUses = (
    std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    std::collections::BTreeSet<String>,
);

impl StudioHost {
    pub(super) fn scene_uses(&self) -> std::rc::Rc<SceneUses> {
        let root = self.project.borrow().root().to_path_buf();
        let stamp = self.disk_looks.scenes(&root, scene_files_stamp);
        if let Some((known, uses)) = &*self.scene_uses.borrow()
            && *known == stamp
        {
            return std::rc::Rc::clone(uses);
        }
        let uses = self
            .scene_files
            .borrow_mut()
            .read(&root)
            .unwrap_or_default();
        let cycling = layout::dependency_cycles(&uses)
            .into_iter()
            .flatten()
            .collect();
        let found = std::rc::Rc::new((uses, cycling));
        *self.scene_uses.borrow_mut() = Some((stamp, std::rc::Rc::clone(&found)));
        found
    }

    pub(super) fn scene_template(&self, key: &str) -> Result<Arc<SceneTemplate>, String> {
        if let Some(template) = self
            .project
            .borrow()
            .files()
            .and_then(|files| files.templates.get(key).cloned())
        {
            return Ok(template);
        }
        let template = self
            .source_scene(key)?
            .template(self.project.borrow().root())
            .map_err(|error| error.to_string())?;
        self.project
            .borrow_mut()
            .note_template(Arc::clone(&template));
        Ok(template)
    }

    fn source_scene(
        &self,
        key: &str,
    ) -> Result<asterune_studio_services::project::SourceScene, String> {
        self.project
            .borrow()
            .source_scene(key)
            .map_err(|error| error.to_string())
    }

    fn in_instance(&self, id: InstanceId) -> Result<InInstance, String> {
        let (source, instance_uid, uid) = {
            let project = self.project.borrow();
            let arena = project.document().arena();
            let instance = scene::outermost_instance(arena, id)
                .ok_or("The selected node is outside a scene instance")?;
            let link = arena
                .get(instance)
                .and_then(|node| node.scene.as_deref())
                .ok_or("The selected node is outside a scene instance")?;
            if link.is_broken() {
                return Err(format!("failed to read scene '{}'", link.source));
            }
            (
                link.source.clone(),
                arena.unique_id(instance).ok_or("the instance has no id")?,
                arena.unique_id(id).ok_or("The selected node has no ID")?,
            )
        };
        let template = self.scene_template(&source)?;
        let source_uid = if uid == instance_uid {
            template.root_uid()
        } else {
            scene::source_id(instance_uid, uid)
        };
        let source_node = template.node(source_uid);
        Ok(InInstance {
            template,
            source_node,
        })
    }

    pub(super) fn scene_overrides(&self, id: InstanceId) -> Result<Value, String> {
        let place = self.in_instance(id)?;
        let Some(source) = place.source_node else {
            return Ok(json!({ "added": true, "source": place.template.key, "properties": [] }));
        };
        let project = self.project.borrow();
        let arena = project.document().arena();
        let differing: Vec<&str> = differing(arena, id, &place.template.arena, source).collect();
        let attributes = arena.get(id).map(|node| &node.attributes)
            != place
                .template
                .arena
                .get(source)
                .map(|node| &node.attributes);
        let tags = arena.get(id).map(|node| &node.tags)
            != place.template.arena.get(source).map(|node| &node.tags);
        Ok(json!({
            "added": false,
            "source": place.template.key,
            "properties": differing,
            "attributes": attributes,
            "tags": tags,
        }))
    }

    fn source_value(
        &self,
        id: InstanceId,
        property: &str,
    ) -> Result<(InInstance, Variant), String> {
        let place = self.in_instance(id)?;
        let source = place
            .source_node
            .ok_or("Cannot revert this node. It exists only in this instance")?;
        let value = reflection::slots(&place.template.arena, source)
            .into_iter()
            .find(|slot| slot.name == property)
            .map(|slot| slot.value)
            .ok_or_else(|| format!("The source node has no {property} property"))?;
        Ok((place, value))
    }

    pub(super) fn revert_override(&self, id: InstanceId, property: &str) -> Result<Value, String> {
        let (_, value) = self.source_value(id, property)?;
        self.project
            .borrow_mut()
            .document_mut()
            .set_reflected_property(id, property, value)
            .map_err(|error| format!("{error:#}"))?;
        Ok(Value::Null)
    }

    pub(super) fn apply_override(&self, id: InstanceId, property: &str) -> Result<Value, String> {
        let place = self.in_instance(id)?;
        let source = place.source_node.ok_or(
            "This node exists only in this instance. Add it to the source scene to share it",
        )?;
        let source_uid = place
            .template
            .arena
            .unique_id(source)
            .ok_or("the source node has no id")?;
        let value = reflection::slots(self.project.borrow().document().arena(), id)
            .into_iter()
            .find(|slot| slot.name == property)
            .map(|slot| slot.value)
            .ok_or_else(|| format!("The instance has no {property} property"))?;
        let project_root = self.project.borrow().root().to_path_buf();
        let source = self.source_scene(&place.template.key)?;
        source.writable().map_err(|error| error.to_string())?;
        let (root, key) = (source.root.clone(), source.key.clone());
        let (mut world, files) = source
            .read(&project_root)
            .map_err(|error| error.to_string())?;
        let target = world
            .instances()
            .iter()
            .find(|node| world.instances().unique_id(node.id) == Some(source_uid))
            .map(|node| node.id)
            .ok_or_else(|| format!("scene '{key}' no longer has that node"))?;
        reflection::write(world.instances_mut(), target, property, value)
            .map_err(|error| format!("{property}: {error:?}"))?;
        let changed: std::collections::HashSet<InstanceId> = [target].into();
        let plan = layout::plan_save(
            &root,
            &files,
            world.instances(),
            layout::Changes::Some {
                changed: &changed,
                touched: &Default::default(),
            },
            &layout::SaveOptions::default(),
        )
        .map_err(|error| error.to_string())?;
        let mut written = Vec::new();
        layout::apply_plan(&root, plan, &mut |event| {
            if let layout::FileEvent::Written(file) = event {
                written.push(file.to_owned());
            }
        })
        .map_err(|error| error.to_string())?;
        let template = source
            .template(&project_root)
            .map_err(|error| error.to_string())?;
        self.project.borrow_mut().note_template(template);
        Ok(json!({ "scene": source.named, "written": written }))
    }

    pub(super) fn make_scene(&self, payload: &Value) -> Result<Value, String> {
        let key = payload
            .text("key")
            .ok_or("makeScene requires a key for the new scene")?
            .trim()
            .trim_matches('/')
            .to_owned();
        let id = match payload.uint("id") {
            Some(id) if self.project.borrow().document().arena().get(id).is_some() => id,
            Some(_) => return Err("target instance no longer exists".into()),
            None => {
                let project = self.project.borrow();
                let ids: Vec<InstanceId> = project.document().selection().collect();
                match ids[..] {
                    [id] => id,
                    _ => return Err("select a single instance to extract as a scene".into()),
                }
            }
        };
        {
            let mut project = self.project.borrow_mut();
            project.document_mut().ensure_unique_ids(id);
        }
        let made = {
            let project = self.project.borrow();
            let templates = project
                .files()
                .map(|files| files.templates.clone())
                .unwrap_or_default();
            let root = project.root().to_path_buf();
            let lookup = |key: &str| -> Option<Arc<SceneTemplate>> {
                templates.get(key).cloned().or_else(|| {
                    layout::read_scene_template(&root, key, &layout::ReadOptions::default()).ok()
                })
            };
            layout::make_scene(&root, &key, project.document().arena(), id, &lookup)
                .map_err(|error| error.to_string())?
        };
        let mut project = self.project.borrow_mut();
        project.note_template(Arc::clone(&made.template));
        project
            .document_mut()
            .adopt_as_instance(id, &key, made.source_ids)
            .map_err(|error| format!("{error:#}"))?;
        project
            .refresh_game()
            .map_err(|error| format!("{error:#}"))?;
        project.refresh_assets_module();
        drop(project);
        self.push(json!({ "kind": "scenesChanged", "key": Value::Null }));
        Ok(json!({ "key": key, "id": id }))
    }

    pub(super) fn edit_in_context(&self, id: InstanceId) -> Result<Value, String> {
        let uid = {
            let project = self.project.borrow();
            let arena = project.document().arena();
            let node = arena.get(id).ok_or("target instance no longer exists")?;
            if node.scene.as_ref().is_none_or(|link| link.is_broken()) {
                return Err("in-context editing requires a valid scene instance".into());
            }
            arena.unique_id(id).ok_or("the instance has no id")?
        };
        self.in_context.set(Some((id, uid)));
        self.announce_document();
        self.push(json!({ "kind": "scenesChanged", "key": Value::Null }));
        Ok(json!({ "id": id }))
    }

    pub(super) fn finish_in_context(&self, apply: bool) -> Result<Value, String> {
        let Some((id, uid)) = self.in_context.take() else {
            return Ok(json!({ "applied": false }));
        };
        self.announce_document();
        self.push(json!({ "kind": "scenesChanged", "key": Value::Null }));
        if !apply {
            return Ok(json!({ "applied": false }));
        }
        {
            let project = self.project.borrow();
            if project.document().arena().unique_id(id) != Some(uid) {
                return Err("The scene instance being edited no longer exists".into());
            }
        }
        let copy = self.project.borrow().document().arena().share();
        let key = self.write_to_source(&copy, id, false)?;
        Ok(json!({ "applied": true, "scene": key }))
    }

    pub(super) fn write_to_source(
        &self,
        document_copy: &asterune_game_core::instance::InstanceArena,
        id: InstanceId,
        own: bool,
    ) -> Result<String, String> {
        let key = document_copy
            .get(id)
            .and_then(|node| node.scene.as_deref())
            .ok_or("The selected instance is no longer linked to a source scene")?
            .source
            .clone();
        let project_root = self.project.borrow().root().to_path_buf();
        let source = self.source_scene(&key)?;
        source.writable().map_err(|error| error.to_string())?;
        let (mut world, files) = source
            .read_with_content(&project_root, document_copy, id, own)
            .map_err(|error| format!("{error:#}"))?;
        layout::write_scene(&source.root, &files, world.instances_mut(), false)
            .map_err(|error| error.to_string())?;
        let template = source
            .template(&project_root)
            .map_err(|error| error.to_string())?;
        self.project.borrow_mut().note_template(template);
        Ok(key)
    }

    pub(super) fn set_scene_about(
        &self,
        key: &str,
        title: &str,
        summary: &str,
        tags: &[String],
    ) -> Result<Value, String> {
        if asterune_game_core::scene::split_package_key(key).is_some() {
            return Err(format!("'{key}' belongs to a package and is read-only"));
        }
        let root = self.project.borrow().root().to_path_buf();
        let file = layout::set_scene_about(&root, key, title, summary, tags)
            .map_err(|error| error.to_string())?;
        asterune_studio_services::session::watch::note_own_write(&file);
        let failed = |error: anyhow::Error| format!("{error:#}");
        self.project
            .borrow_mut()
            .note_scene_about(key, title, summary, tags)
            .map_err(failed)?;
        for (_, place) in self.parked.borrow_mut().iter_mut() {
            place
                .note_scene_about(key, title, summary, tags)
                .map_err(failed)?;
        }
        self.push(json!({ "kind": "scenesChanged", "key": Value::Null }));
        Ok(Value::Null)
    }

    pub(super) fn delete_scene(&self, key: &str) -> Result<Value, String> {
        {
            let project = self.project.borrow();
            let parked = self.parked.borrow();
            let open = project.scene_key() == Some(key)
                || parked.holds(key)
                || parked.is_beside(&project, key);
            if open {
                return Err(format!("Close scene '{key}' before deleting it"));
            }
            if project.is_dirty() || parked.any_dirty() {
                return Err("Save changes before deleting a scene".into());
            }
        }
        let root = self.project.borrow().root().to_path_buf();
        let removed = layout::delete_scene(&root, key).map_err(|error| error.to_string())?;
        {
            let mut project = self.project.borrow_mut();
            project
                .refresh_game()
                .map_err(|error| format!("{error:#}"))?;
            project.refresh_assets_module();
        }
        self.push(json!({ "kind": "scenesChanged", "key": Value::Null }));
        Ok(json!({ "removed": removed }))
    }

    pub(super) fn open_beside(&self, key: &str) -> Result<Value, String> {
        {
            let project = self.project.borrow();
            if project.scene_key() == Some(key) {
                return Err(format!("'{key}' is already the active scene"));
            }
            if project
                .document()
                .beside()
                .iter()
                .any(|(_, known)| known == key)
            {
                return Err(format!(
                    "'{key}' is already loaded alongside the current scene"
                ));
            }
            let parked = self.parked.borrow();
            let loading = self
                .loading
                .borrow()
                .as_ref()
                .is_some_and(|load| load.key() == key);
            if parked.holds(key) || loading {
                return Err(format!(
                    "Close or cancel loading '{key}' before loading it alongside the current scene"
                ));
            }
            if parked.is_beside(&project, key) {
                return Err(format!("Unload '{key}' from the other scene first"));
            }
        }
        self.source_scene(key)?
            .writable()
            .map_err(|error| error.to_string())?;
        let template = self.scene_template(key)?;
        let title = self
            .place_name(key)
            .unwrap_or_else(|| scene::root_name(key).to_owned());
        let id = {
            let mut project = self.project.borrow_mut();
            let document = project.document_mut();
            let id = document
                .open_beside(template, &title)
                .map_err(|error| format!("{error:#}"))?;
            document.set_selection(std::iter::once(id));
            id
        };
        let project = self.project.borrow();
        if let (Some(uid), Some(digest)) = (
            project.document().arena().unique_id(id),
            content_digest(project.document().arena(), id),
        ) {
            self.beside_saved.borrow_mut().insert(uid, digest);
        }
        drop(project);
        self.beside_seen.borrow_mut().take();
        self.announce_document();
        self.push(json!({ "kind": "scenesChanged", "key": Value::Null }));
        Ok(json!({ "id": id }))
    }

    pub(super) fn close_beside(&self, key: &str) -> Result<Value, String> {
        let id = self
            .project
            .borrow()
            .document()
            .beside()
            .into_iter()
            .find_map(|(id, known)| (known == key).then_some(id))
            .ok_or_else(|| format!("'{key}' is not loaded alongside the current scene"))?;
        self.project
            .borrow_mut()
            .document_mut()
            .close_beside(id)
            .map_err(|error| format!("{error:#}"))?;
        self.announce_document();
        self.push(json!({ "kind": "scenesChanged", "key": Value::Null }));
        Ok(Value::Null)
    }

    pub(super) fn beside_rows(
        &self,
        project: &crate::StudioProject,
    ) -> std::rc::Rc<Vec<(InstanceId, String, bool)>> {
        let document = project.document();
        let at = (document.load_token(), document.revision());
        let beside = document.beside();
        let known = self.beside_seen.borrow().clone();
        if let Some(((token, revision), rows)) = known
            && token == at.0
        {
            if revision == at.1 {
                return rows;
            }
            let same = rows.len() == beside.len()
                && rows
                    .iter()
                    .zip(&beside)
                    .all(|((id, key, _), (now, named))| id == now && key == named);
            let untouched = same
                && document.changes_since(revision).is_some_and(|records| {
                    !records.iter().any(|record| {
                        let set = &record.set;
                        let inside = |id: &InstanceId, ancestors: &[InstanceId]| {
                            rows.iter()
                                .any(|(at, _, _)| at == id || ancestors.contains(at))
                        };
                        set.everything
                            || set.is_empty()
                            || set
                                .added
                                .iter()
                                .any(|(id, ghost)| inside(id, &ghost.ancestors))
                            || set
                                .removed
                                .iter()
                                .any(|(id, ghost)| inside(id, &ghost.ancestors))
                            || set
                                .changed
                                .iter()
                                .any(|(id, (ghost, _))| inside(id, &ghost.ancestors))
                    })
                });
            if untouched {
                *self.beside_seen.borrow_mut() = Some((at, std::rc::Rc::clone(&rows)));
                return rows;
            }
        }
        let arena = document.arena();
        let saved = self.beside_saved.borrow();
        let rows: std::rc::Rc<Vec<_>> = std::rc::Rc::new(
            beside
                .into_iter()
                .map(|(id, key)| {
                    let known = arena.unique_id(id).and_then(|uid| saved.get(&uid).copied());
                    let dirty = known.is_none() || known != content_digest(arena, id);
                    (id, key, dirty)
                })
                .collect(),
        );
        *self.beside_seen.borrow_mut() = Some((at, std::rc::Rc::clone(&rows)));
        rows
    }

    pub(super) fn save_beside(&self) -> Result<(), String> {
        let mut changed = Vec::new();
        {
            let project = self.project.borrow();
            let parked = self.parked.borrow();
            let saved = self.beside_saved.borrow();
            let documents = std::iter::once(&*project)
                .chain(parked.iter().map(|(_, place)| place))
                .map(|place| place.document());
            for document in documents {
                let arena = document.arena();
                for (id, _) in document.beside() {
                    let Some(uid) = arena.unique_id(id) else {
                        continue;
                    };
                    let digest = content_digest(arena, id);
                    if digest.is_none() || saved.get(&uid).copied() != digest {
                        changed.push((arena.share(), id, uid, digest));
                    }
                }
            }
        }
        for (arena, id, uid, digest) in changed {
            self.write_to_source(&arena, id, true)?;
            if let Some(digest) = digest {
                self.beside_saved.borrow_mut().insert(uid, digest);
            }
            self.beside_seen.borrow_mut().take();
        }
        Ok(())
    }

    pub(super) fn scene_dependencies(&self) -> Result<Value, String> {
        let root = self.project.borrow().root().to_path_buf();
        let uses = self
            .scene_files
            .borrow_mut()
            .read(&root)
            .map_err(|error| error.to_string())?;
        let cycles = layout::dependency_cycles(&uses);
        let scenes: Vec<Value> = uses
            .iter()
            .map(|(key, used)| {
                let used_by: Vec<&String> = uses
                    .iter()
                    .filter(|(_, theirs)| theirs.contains(key))
                    .map(|(other, _)| other)
                    .collect();
                let missing: Vec<&String> = used
                    .iter()
                    .filter(|used| !uses.contains_key(*used))
                    .collect();
                json!({ "key": key, "uses": used, "usedBy": used_by, "missing": missing })
            })
            .collect();
        Ok(json!({ "scenes": scenes, "cycles": cycles }))
    }

    pub(super) fn find_references(&self, key: &str) -> Result<Value, String> {
        let root = self.project.borrow().root().to_path_buf();
        let found = if key.starts_with(asterune_game_core::assets::SCHEME) {
            layout::asset_references(&root, key)
        } else {
            layout::scene_references(&root, key)
        }
        .map_err(|error| error.to_string())?;
        Ok(json!({ "key": key, "references": found }))
    }

    pub(super) fn rename_scene(&self, from: &str, to: &str) -> Result<Value, String> {
        let mut renamed = self.rename_scenes(&[(from.to_owned(), to.to_owned())])?;
        Ok(renamed.remove(0))
    }

    pub(super) fn rename_scenes(&self, moves: &[(String, String)]) -> Result<Vec<Value>, String> {
        if self.project.borrow().is_dirty() || self.parked.borrow().any_dirty() {
            return Err("Save changes before renaming scenes".into());
        }
        if let Some(load) = self.loading.borrow().as_ref() {
            return Err(format!(
                "Wait for '{}' to load before renaming scenes",
                load.key()
            ));
        }
        let root = self.project.borrow().root().to_path_buf();
        let mut done: Vec<(&str, &str, layout::references::Renamed)> = Vec::new();
        for (from, to) in moves {
            let (from, to) = (from.as_str(), to.trim().trim_matches('/'));
            match layout::rename_scene(&root, from, to) {
                Ok(renamed) => done.push((from, to, renamed)),
                Err(error) => {
                    let mut problem = error.to_string();
                    for (from, to, _) in done.iter().rev() {
                        if let Err(undo) = layout::rename_scene(&root, to, from) {
                            problem = format!(
                                "{problem}. Could not rename '{to}' back to '{from}': {undo}"
                            );
                        }
                    }
                    return Err(problem);
                }
            }
        }
        for (from, to, _) in &done {
            self.scene_previews.changed(Some(from));
            self.scene_previews.changed(Some(to));
        }
        let open = self.project.borrow().scene_key().map(str::to_owned);
        let followed = done
            .iter()
            .find(|(from, _, _)| open.as_deref() == Some(*from))
            .map(|(_, to, _)| *to);
        let keys: Vec<(&str, &str)> = done.iter().map(|(from, to, _)| (*from, *to)).collect();
        for (scene, problem) in self.parked.borrow_mut().reread(&keys) {
            self.push(json!({
                "kind": "output",
                "severity": "warning",
                "text": tr!("project.messages.scene_closed_after_rename", scene = scene, problem = problem),
            }));
        }
        {
            let mut project = self.project.borrow_mut();
            project
                .refresh_game()
                .map_err(|error| format!("{error:#}"))?;
            match followed {
                Some(to) => project.reload_renamed(to),
                None => project.reload(),
            }
            .map_err(|error| format!("{error:#}"))?;
            project.refresh_assets_module();
        }
        self.announce_document();
        for (from, to, _) in &done {
            self.push(json!({ "kind": "scenesChanged", "key": to, "from": from }));
        }
        Ok(done
            .into_iter()
            .map(|(from, to, renamed)| {
                json!({
                    "from": from,
                    "to": to,
                    "moved": renamed.moved.iter().map(|(old, new)| json!({ "from": old, "to": new })).collect::<Vec<_>>(),
                    "rewritten": renamed.rewritten,
                    "strings": renamed.strings,
                })
            })
            .collect())
    }
}

fn content_digest(
    arena: &asterune_game_core::instance::InstanceArena,
    id: InstanceId,
) -> Option<u64> {
    use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent};
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut own = InstanceArena::new();
    let holder = own.allocate(ClassId::Folder, "", InstanceComponent::None);
    let copy = own.graft_node_keeping_identity(arena, id, holder).ok()?;
    own.set_name(copy, String::new()).ok()?;
    own.set_world_frame(copy, Default::default());
    asterune_game_core::serialize::save_astx_subtree(&own, copy)
        .ok()?
        .hash(&mut hasher);
    for child in arena.children(id) {
        asterune_game_core::serialize::save_astx_subtree(arena, child)
            .ok()?
            .hash(&mut hasher);
    }
    Some(hasher.finish())
}
