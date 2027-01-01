use asterune_game_core::Payload;
use asterune_game_core::assets::AssetPath;
use asterune_game_core::instance::object::{Pose, Recipe};
use asterune_game_core::instance::{ClassId, InstanceId};
use serde_json::{Value, json};

use super::{StudioHost, unknown_method};
use crate::document::{StudioDocument, composition};
use crate::host::{
    attribute_name, attribute_targets, attributes, geometry, import, linked_subject, properties,
    search, subject, used_by,
};
use crate::i18n::tr;
use crate::{core_scripts, insert, library};

impl StudioHost {
    pub(super) fn document_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "document.search" => {
                let query = payload.text("query").unwrap_or_default();
                let limit = payload.uint("limit").unwrap_or(200).clamp(1, 2000) as usize;
                Ok(self.search(query, limit))
            }
            "document.findInScripts" => {
                let code: Vec<(u64, String, String)> = self
                    .code
                    .borrow_mut()
                    .files
                    .as_mut()
                    .map(|files| {
                        files
                            .sources()
                            .into_iter()
                            .filter_map(|(id, path, file)| {
                                asterune_platform::fs::read_to_string(file)
                                    .ok()
                                    .map(|text| (id, path, text))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let project = self.project.borrow();
                Ok(search::find_in_scripts(
                    project.document().arena(),
                    &code,
                    payload,
                ))
            }
            "document.index" => {
                let project = self.project.borrow();
                Ok(search::index(&project, payload, &self.search_index))
            }
            "document.usedBy" => self.used_by(payload),
            "document.problems" => {
                let project = self.project.borrow();
                let arena = project.document().arena();
                let mut rows = Vec::new();
                for node in arena.iter() {
                    let asterune_game_core::instance::InstanceComponent::Script(script) =
                        &node.component
                    else {
                        continue;
                    };
                    for diagnostic in asterune_game_core::analyze_script_source(&script.source) {
                        rows.push(json!({
                            "id": node.id,
                            "script": node.name,
                            "line": diagnostic.line + 1,
                            "text": diagnostic.message,
                            "incomplete": diagnostic.incomplete_input,
                        }));
                    }
                }
                Ok(json!(rows))
            }
            "document.findScript" => {
                let chunk = payload.text("chunk").unwrap_or_default().trim();
                let (class, name) = match chunk.split_once('.') {
                    Some((class, name))
                        if matches!(class, "Script" | "ModuleScript" | "System") =>
                    {
                        (Some(class), name)
                    }
                    _ => (None, chunk),
                };
                let project = self.project.borrow();
                let arena = project.document().arena();
                let found = arena.iter().find(|node| {
                    matches!(
                        node.component,
                        asterune_game_core::instance::InstanceComponent::Script(_)
                    ) && node.name == name
                        && class.is_none_or(|class| node.class.name() == class)
                });
                Ok(match found {
                    Some(node) => json!({ "id": node.id, "name": node.name }),
                    None => Value::Null,
                })
            }
            "document.findPath" => {
                let path = payload.text("path").unwrap_or_default();
                let project = self.project.borrow();
                let arena = project.document().arena();
                let found = arena
                    .iter()
                    .find(|node| arena.full_name(node.id).as_deref() == Some(path));
                Ok(match found {
                    Some(node) => json!({ "id": node.id }),
                    None => Value::Null,
                })
            }
            "document.children" => {
                let parent = payload.uint("parent");
                Ok(self.children(parent))
            }
            "document.tree" => {
                let open = payload.ids("open").into_iter().collect();
                let components = crate::host::ComponentRows::parse(payload.text("components"));
                Ok(self.tree(&open, payload.text("known"), components))
            }
            "document.ancestors" => {
                let project = self.project.borrow();
                let document = project.document();
                let arena = document.arena();
                let root = document.root();
                let mut open: Vec<u64> = Vec::new();
                for id in payload.ids("ids") {
                    let mut chain = Vec::new();
                    let mut cursor = arena.get(id).and_then(|node| node.parent);
                    while let Some(current) = cursor {
                        if current == root {
                            break;
                        }
                        chain.push(current);
                        cursor = arena.get(current).and_then(|node| node.parent);
                    }
                    chain.reverse();
                    for ancestor in chain {
                        if !open.contains(&ancestor) {
                            open.push(ancestor);
                        }
                    }
                }
                Ok(json!(open))
            }
            "document.insertable" => Ok(self.insertable(payload.uint("target"))),
            "document.propertiesOf" => {
                let id = payload
                    .uint("id")
                    .ok_or_else(|| "document.propertiesOf expects an id".to_owned())?;
                let project = self.project.borrow();
                let document = project.document();
                let Some(node) = document.arena().get(id) else {
                    return Ok(Value::Null);
                };
                Ok(json!({
                    "name": node.name,
                    "class": node.class.name(),
                    "groups": properties::groups(document, Some(id), None),
                }))
            }
            "document.attributes" => {
                let project = self.project.borrow();
                let document = project.document();
                let id = payload.uint("id").or_else(|| document.selection().next());
                Ok(match id {
                    Some(id) => attributes::rows(document, id),
                    None => Value::Array(Vec::new()),
                })
            }
            "document.subject" => {
                let project = self.project.borrow();
                let document = project.document();
                let ids: Vec<u64> = document.selection().collect();
                let mut answer = subject(document, &ids);
                if let [id] = ids[..] {
                    answer["storedAs"] = match project.stored_as_folder(id) {
                        Some(true) => "folder".into(),
                        Some(false) => "file".into(),
                        None => Value::Null,
                    };
                }
                let linked = linked_subject(document, ids.first().copied());
                answer["linked"] = (!ids.is_empty()
                    && ids.iter().all(|id| {
                        document
                            .arena()
                            .get(*id)
                            .is_some_and(|node| node.scene.is_some())
                    }))
                .into();
                answer["prefab"] = linked;
                answer["editingInContext"] = self.in_context.get().is_some().into();
                answer["code"] = json!(super::package_sheets::package_code(document, &ids));
                Ok(answer)
            }
            "document.coreDefaults" => {
                let project = self.project.borrow();
                let deleted: Vec<Value> = project
                    .document()
                    .deleted_core_defaults()
                    .into_iter()
                    .map(|entry| json!({ "id": entry.id, "name": entry.name, "path": entry.path }))
                    .collect();
                Ok(json!({ "deleted": deleted }))
            }
            "document.coreDiff" => {
                let id = payload
                    .uint("id")
                    .ok_or_else(|| "document.coreDiff expects an id".to_owned())?;
                let project = self.project.borrow();
                let Some(diff) = project.document().core_default_diff(id) else {
                    return Ok(Value::Null);
                };
                let engine = tr!(
                    "document.messages.script_engine_default",
                    script = diff.name.as_str()
                );
                let against_current = core_scripts::unified_diff(
                    &engine,
                    &diff.current_default,
                    &tr!(
                        "document.messages.script_place",
                        script = diff.name.as_str()
                    ),
                    &diff.current,
                );
                let since_fork = (diff.base != diff.current_default).then(|| {
                    core_scripts::unified_diff(
                        &tr!(
                            "document.messages.script_original_engine_default",
                            script = diff.name.as_str()
                        ),
                        &diff.base,
                        &engine,
                        &diff.current_default,
                    )
                });
                Ok(json!({
                    "id": diff.id,
                    "name": diff.name,
                    "base": diff.base,
                    "currentDefault": diff.current_default,
                    "current": diff.current,
                    "diff": against_current,
                    "engineMoved": since_fork,
                }))
            }
            "document.history" => {
                let project = self.project.borrow();
                let document = project.document();
                Ok(json!({
                    "undo": document.undo_label(),
                    "redo": document.redo_label(),
                    "subjects": document.undo_subjects(),
                }))
            }
            "document.selectable" => {
                let project = self.project.borrow();
                let arena = project.document().arena();
                let world_root = arena
                    .iter()
                    .find(|node| node.class == ClassId::World)
                    .map(|node| node.id);
                let ids: Vec<u64> = world_root
                    .map(|id| arena.children(id))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|id| !project.document().is_locked(*id))
                    .collect();
                Ok(json!(ids))
            }
            "document.path" => {
                let id = payload
                    .uint("id")
                    .ok_or_else(|| "path expects an id".to_owned())?;
                let project = self.project.borrow();
                Ok(project
                    .document()
                    .arena()
                    .full_name(id)
                    .map(Value::String)
                    .unwrap_or(Value::Null))
            }
            "document.source" => {
                let id = payload
                    .uint("id")
                    .ok_or_else(|| "source expects an id".to_owned())?;
                if crate::code::is_code(id) {
                    return Ok(self.code_source(id));
                }
                if super::packages::is_row(id) {
                    return Ok(self.package_source(id));
                }
                let project = self.project.borrow();
                let arena = project.document().arena();
                let Some(node) = arena.get(id) else {
                    return Ok(Value::Null);
                };
                use asterune_game_core::instance::InstanceComponent;
                let (source, disabled, language) = match &node.component {
                    InstanceComponent::Script(script) => (&script.source, script.disabled, "astra"),
                    InstanceComponent::ShaderSource(shader) => (&shader.source, false, "wgsl"),
                    InstanceComponent::ShaderEffect(effect) => (&effect.source, false, "wgsl"),
                    _ => return Ok(Value::Null),
                };
                Ok(json!({
                    "id": id,
                    "name": node.name,
                    "class": node.class.name(),
                    "source": source,
                    "disabled": disabled,
                    "language": language,
                }))
            }
            "document.analyze" => {
                let source = payload.text("source").unwrap_or_default();
                let diagnostics: Vec<Value> = asterune_game_core::analyze_script_source(source)
                    .into_iter()
                    .map(|diagnostic| {
                        json!({
                            "line": diagnostic.line + 1,
                            "message": diagnostic.message,
                            "incomplete": diagnostic.incomplete_input,
                        })
                    })
                    .collect();
                Ok(json!(diagnostics))
            }
            "document.transforms" => {
                let project = self.project.borrow();
                let arena = project.document().arena();
                let mut chosen: Vec<InstanceId> = Vec::new();
                for id in project.document().selection() {
                    let is_part = arena.is_object(id);
                    let target =
                        asterune_game_core::instance::placement::placement_target(arena, id);
                    let members = if is_part {
                        vec![id]
                    } else if let Some(target) = target {
                        vec![target]
                    } else {
                        arena.descendants(id)
                    };
                    for member in members {
                        if !chosen.contains(&member) {
                            chosen.push(member);
                        }
                    }
                }
                let colliders = project.document().collider_focus(chosen.iter().copied());
                let transforms: Vec<Value> = chosen
                    .into_iter()
                    .filter_map(|id| {
                        let Some(object) = arena.object(id) else {
                            let placed = asterune_game_core::instance::placement::world_placement(
                                arena, id,
                            )?;
                            let (x, y, z) = placed.rotation.to_euler(glam::EulerRot::XYZ);
                            let size = placed.size.unwrap_or(glam::Vec3::ONE);
                            return Some(json!({
                                "id": id,
                                "position": placed.position.to_array(),
                                "rotation": [x.to_degrees(), y.to_degrees(), z.to_degrees()],
                                "size": size.to_array(),
                            }));
                        };
                        let world = arena.world_pose(id)?;
                        let (position, rotation) = self
                            .animation
                            .staged(id)
                            .unwrap_or((world.position, world.rotation));
                        let (x, y, z) = rotation.to_euler(glam::EulerRot::XYZ);
                        let size = if colliders.contains(&id) {
                            object.collider_size().unwrap_or_else(|| object.size())
                        } else {
                            object.size()
                        };
                        Some(json!({
                            "id": id,
                            "position": [position.x, position.y, position.z],
                            "rotation": [x.to_degrees(), y.to_degrees(), z.to_degrees()],
                            "size": [size.x, size.y, size.z],
                            "shaped": object.geometry.is_some() || object.collider.is_some(),
                        }))
                    })
                    .collect();
                Ok(json!(transforms))
            }
            "document.beginTransform" => {
                self.project
                    .borrow_mut()
                    .document_mut()
                    .begin_transform(payload.text("label").unwrap_or("Transform"));
                Ok(Value::Null)
            }
            "document.endTransform" => {
                self.project.borrow_mut().document_mut().end_transform();
                Ok(Value::Null)
            }
            other => Err(unknown_method(other)),
        }
    }
}

impl StudioHost {
    pub(super) fn command(&self, name: &str, payload: &Value) -> Result<Value, String> {
        let Some(reason) = self.collaborate_read_only() else {
            return self.command_here(name, payload);
        };
        let steps = |host: &StudioHost| host.project.borrow().document().steps_recorded();
        if matches!(name, "undo" | "redo") {
            return Err(reason);
        }
        self.project.borrow_mut().document_mut().end_coalescing();
        let before = steps(self);
        let answer = self.command_here(name, payload)?;
        if steps(self) != before {
            let _ = self.project.borrow_mut().document_mut().undo();
            self.announce_document();
            return Err(reason);
        }
        Ok(answer)
    }

    fn command_here(&self, name: &str, payload: &Value) -> Result<Value, String> {
        if self.project.borrow().is_pending() {
            return Err(tr!("common.labels.place_loading_progress"));
        }
        if matches!(name, "transform" | "setProperty")
            && let Some(answer) = self.pose_drag(payload)
        {
            self.announce_selection();
            if let Some(event) = self.events.borrow_mut().last_mut() {
                event["transformOnly"] = json!(true);
            }
            return Ok(answer);
        }
        let parent = matches!(name, "insert" | "insertObject")
            .then(|| {
                payload
                    .uint("parent")
                    .filter(|id| self.project.borrow().document().arena().get(*id).is_some())
                    .or_else(|| self.insertion_parent())
            })
            .flatten();
        let properties_only = self.edits_object_values_only(name, payload);
        let paste_into = (name == "paste").then(|| self.paste_parent()).flatten();
        let importing = matches!(name, "importModel" | "importFile")
            .then(|| self.insertion_parent())
            .flatten();
        if name == "importModel" && payload.flag("background") {
            return self.place_model_in_background(payload, importing);
        }
        if name == "importModel" {
            self.require_task_resource("assets")?;
        }
        if name == "geometry.combine" && payload.flag("background") {
            return self.combine_in_background(payload);
        }
        if name == "fracture.preview" {
            return self.preview_fracture(payload);
        }
        if name == "fracture.apply"
            && payload.get("background").and_then(Value::as_bool) != Some(false)
        {
            return self.fracture_in_background(payload);
        }
        let scene = (name == "insertScene")
            .then(|| -> Result<_, String> {
                let project = self.project.borrow();
                let key = payload
                    .text("key")
                    .ok_or("insertScene requires a scene key")?;
                if project.scene_key() == Some(key) {
                    return Err(tr!("document.errors.cannot_place_copy_inside_source"));
                }
                let template = asterune_game_core::layout::read_scene_template(
                    project.root(),
                    key,
                    &asterune_game_core::layout::ReadOptions::default(),
                )
                .map_err(|error| error.to_string())?;
                let parent = payload
                    .uint("parent")
                    .filter(|id| project.document().arena().get(*id).is_some())
                    .or_else(|| scene_parent(&project))
                    .ok_or("Cannot insert a scene without a root instance in the current scene")?;
                Ok((template, parent))
            })
            .transpose()?;
        let mut project = self.project.borrow_mut();
        if let Some((template, _)) = &scene {
            project.note_template(std::sync::Arc::clone(template));
        }
        let assets_root = library::root(&project);
        let document = project.document_mut();
        let mut deleted_users = Vec::new();
        let result = match name {
            "undo" => document.undo().map(|changed| json!(changed)),
            "redo" => document.redo().map(|changed| json!(changed)),
            "delete" if !document.component_focus().is_empty() => {
                let rows = document.component_focus().to_vec();
                remove_rows_answer(document, &rows, payload.flag("withDependents"))
            }
            "removeComponentRows" => component_rows(payload).and_then(|rows| {
                remove_rows_answer(document, &rows, payload.flag("withDependents"))
            }),
            "copy" if !document.component_focus().is_empty() => {
                let rows = document.component_focus().to_vec();
                document.copy_components(&rows).map(|count| json!(count))
            }
            "cut" if !document.component_focus().is_empty() => {
                let rows = document.component_focus().to_vec();
                document.cut_components(&rows).map(|count| json!(count))
            }
            "paste" if !document.component_clipboard().is_empty() => {
                let ids: Vec<InstanceId> = document.selection().collect();
                paste_components_answer(document, &ids, payload)
            }
            "duplicate" if !document.component_focus().is_empty() => {
                document.duplicate_focus().map(|count| json!(count))
            }
            "setComponentEnabled" => (|| -> anyhow::Result<Value> {
                let request = payload.require();
                let id = request.uint("id")?;
                let name = request.text("name")?.to_owned();
                let on = payload.boolean("on").unwrap_or(true);
                document.set_component_enabled(&[id], &name, on)?;
                Ok(Value::Null)
            })(),
            "delete" => {
                let ids: Vec<InstanceId> = document.selection().collect();
                let users = used_by::deleted_users(document.arena(), &ids);
                document.delete(ids).map(|()| {
                    deleted_users = users;
                    Value::Null
                })
            }
            "insertScene" => match scene {
                Some((template, parent)) => {
                    let surface = Surface::read(payload);
                    let title = asterune_game_core::scene::root_name(&template.key).to_owned();
                    document
                        .batched(format!("Insert {title}"), |document| {
                            let id = document.insert_scene(template, parent)?;
                            if let Some(surface) = surface
                                && let Some((center, size)) = document.arena().object_bounds(id)
                                && let Some(pivot) = document.arena().world_pose(id)
                            {
                                let rested = asterune_engine::rest_on_surface(
                                    surface.point.into(),
                                    surface.normal.into(),
                                    size,
                                    surface.snap,
                                    glam::Vec3::ZERO,
                                );
                                document.edit("Place", |arena| {
                                    arena.move_object_to(id, pivot.position + (rested - center));
                                    Ok(())
                                })?;
                            }
                            Ok(id)
                        })
                        .map(|id| {
                            document.set_selection(std::iter::once(id));
                            json!(id)
                        })
                }
                None => Err(anyhow::anyhow!("insertScene requires a scene key")),
            },
            "unlink" => {
                let ids: Vec<InstanceId> = document.selection().collect();
                document.unlink(ids).map(|count| json!(count))
            }
            "duplicate" => {
                let ids: Vec<InstanceId> = document.selection().collect();
                let mut clones = Vec::with_capacity(ids.len());
                let mut failure = None;
                for id in ids {
                    match document.duplicate(id) {
                        Ok(clone) => clones.push(clone),
                        Err(error) => {
                            failure = Some(error);
                            break;
                        }
                    }
                }
                match failure {
                    Some(error) => Err(error),
                    None => {
                        document.set_selection(clones.iter().copied());
                        Ok(json!(clones))
                    }
                }
            }
            "copy" => {
                let ids: Vec<InstanceId> = document.selection().collect();
                document.copy(ids).map(|count| json!(count))
            }
            "cut" => {
                let ids: Vec<InstanceId> = document.selection().collect();
                document.cut(ids).map(|count| json!(count))
            }
            "paste" => document.paste(paste_into).map(|ids| json!(ids)),
            "group" => {
                let ids: Vec<InstanceId> = document.selection().collect();
                document.group(ids).map(|id| json!(id))
            }
            "ungroup" => {
                let ids: Vec<InstanceId> = document.selection().collect();
                document.ungroup(ids).map(|ids| json!(ids))
            }
            "lock" => {
                let ids: Vec<InstanceId> = document.selection().collect();
                let value = payload.boolean("value");
                document.set_locked(ids, value).map(|on| json!(on))
            }
            "physics" => (|| -> anyhow::Result<Value> {
                let ids: Vec<InstanceId> = document.selection().collect();
                let mode = match payload.text("mode") {
                    None => None,
                    Some(name) => Some(crate::document::PhysicsMode::from_name(name).ok_or_else(
                        || anyhow::anyhow!("{name} is not Static, Dynamic or Kinematic"),
                    )?),
                };
                Ok(json!(document.set_physics(ids, mode)?.name()))
            })(),
            "transform" => {
                let name = payload
                    .text("name")
                    .ok_or_else(|| "transform expects a property name".to_owned())?;
                let edits = payload
                    .array("edits")
                    .ok_or_else(|| "transform expects edits".to_owned())?;
                let property =
                    crate::document::TransformProperty::from_name(name).ok_or_else(|| {
                        tr!("document.errors.name_not_transform_property", name = name)
                    })?;
                let edits: Vec<(InstanceId, [f32; 3])> = edits
                    .iter()
                    .filter_map(|edit| {
                        let id = edit.uint("id")?;
                        let value = edit.get("value")?.as_array()?;
                        let mut axes = [0.0f32; 3];
                        for (axis, slot) in value.iter().zip(axes.iter_mut()) {
                            *slot = axis.as_f64()? as f32;
                        }
                        Some((id, axes))
                    })
                    .collect();
                if edits.is_empty() {
                    return Ok(Value::Null);
                }
                let colliders = if property == crate::document::TransformProperty::Size {
                    document.collider_focus(edits.iter().map(|(id, _)| *id))
                } else {
                    Vec::new()
                };
                let (own, shapes): (Vec<_>, Vec<_>) = edits
                    .into_iter()
                    .partition(|(id, _)| colliders.contains(id));
                document
                    .transform_with_colliders(property, &shapes, &own)
                    .map(|()| Value::Null)
            }
            "guiTransform" => (|| -> anyhow::Result<Value> {
                use asterune_game_core::reflection::{UDimValue, Variant};
                let edits = payload
                    .array("edits")
                    .ok_or_else(|| anyhow::anyhow!("guiTransform expects edits"))?;
                let udim = |values: &[Value], at: usize| UDimValue {
                    scale: values.get(at).and_then(Value::as_f64).unwrap_or(0.0) as f32,
                    offset: values
                        .get(at + 1)
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                        .round() as i32,
                };
                let mut writes = Vec::with_capacity(edits.len());
                for edit in edits {
                    let id = edit.require().id("id").map_err(anyhow::Error::msg)?;
                    let name = edit
                        .require()
                        .text("name")
                        .map_err(anyhow::Error::msg)?
                        .to_owned();
                    let value = if let Some(values) = edit.get("udim2").and_then(Value::as_array) {
                        Variant::UDim2([udim(values, 0), udim(values, 2)])
                    } else if let Some(values) = edit.get("udim").and_then(Value::as_array) {
                        Variant::UDim(udim(values, 0))
                    } else if let Some(value) = edit.get("int").and_then(Value::as_i64) {
                        Variant::Int(value)
                    } else {
                        return Err(anyhow::anyhow!("guiTransform: {name} has no value"));
                    };
                    writes.push((id, name, value));
                }
                document.write_gui_drag(writes)?;
                Ok(Value::Null)
            })(),
            "reparent" => {
                let id = payload.require().id("id").map_err(anyhow::Error::msg);
                let parent = payload.require().id("parent").map_err(anyhow::Error::msg);
                match (id, parent) {
                    (Ok(id), Ok(parent)) => {
                        document.reparent(id, Some(parent)).map(|()| Value::Null)
                    }
                    (Err(error), _) | (_, Err(error)) => Err(error),
                }
            }
            "rename" => {
                let id = payload
                    .uint("id")
                    .ok_or_else(|| "rename expects an id".to_owned())?;
                let to = payload.text("name").unwrap_or("");
                document.rename(id, to).map(|()| Value::Null)
            }
            "insertObject" => {
                let shape = match payload.text("shape") {
                    None => None,
                    Some(name) => Some(
                        asterune_game_core::instance::object::Shape::from_name(name)
                            .ok_or_else(|| tr!("document.errors.name_not_shape", name = name))?,
                    ),
                };
                let preset = match (payload.text("recipe"), shape) {
                    (Some(name), _) => Recipe::from_key(name)
                        .ok_or_else(|| tr!("document.errors.name_not_shape", name = name))?,
                    (None, Some(shape)) => Recipe::of_shape(shape),
                    (None, None) => Recipe::Block,
                };
                let with: Vec<&str> = payload
                    .get("with")
                    .and_then(Value::as_array)
                    .map(|names| names.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                let size = payload.get("size").and_then(|size| {
                    serde_json::from_value::<[f32; 3]>(size.clone())
                        .ok()
                        .map(glam::Vec3::from)
                });
                let physics = payload
                    .text("physics")
                    .and_then(crate::document::PhysicsMode::from_name);
                let surface = Surface::read(payload);
                let rest = surface.map(|surface| {
                    move |made: glam::Vec3| {
                        asterune_engine::rest_on_surface(
                            surface.point.into(),
                            surface.normal.into(),
                            size.unwrap_or(made),
                            surface.snap,
                            glam::Vec3::ZERO,
                        )
                    }
                });
                let parent = document
                    .insert_destination(preset.class(), parent)
                    .or(parent);
                document.batched(format!("Insert {}", preset.key()), |document| {
                    document
                        .insert_object_at(
                            preset,
                            parent,
                            rest.as_ref()
                                .map(|rest| rest as &dyn Fn(glam::Vec3) -> glam::Vec3),
                        )
                        .and_then(|id| {
                            if let Some(shape) = shape
                                && preset.shape() != Some(shape)
                            {
                                document.set_reflected_property(
                                    id,
                                    "Geometry.Shape",
                                    asterune_game_core::reflection::Variant::Enum(
                                        asterune_game_core::reflection::EnumValue {
                                            enum_name: "Shape",
                                            value: shape as u32,
                                        },
                                    ),
                                )?;
                            }
                            if let Some(size) = size {
                                document.set_reflected_property(
                                    id,
                                    "Geometry.Size",
                                    asterune_game_core::reflection::Variant::Vector3(
                                        size.to_array(),
                                    ),
                                )?;
                            }
                            if physics.is_some() {
                                document.set_physics([id], physics)?;
                            }
                            for component in &with {
                                document.add_components(&[id], component)?;
                            }
                            if let Some(name) = payload.text("name") {
                                document.rename(id, name)?;
                            }
                            if preset == Recipe::DecalProjector {
                                place(document, id, surface);
                            }
                            place_gui(document, id, payload)?;
                            document.set_selection([id]);
                            Ok(json!(id))
                        })
                })
            }
            "importModel" => {
                let mut jobs = self.model_import.jobs.borrow_mut();
                let Some(import::Import::Reading(job)) =
                    jobs.get_mut(payload.text("key").unwrap_or(""))
                else {
                    return Err(tr!("document.labels.no_model_selected_import"));
                };
                let options = import::options_from(payload);
                if !import::same_options(job.options(), &options) {
                    job.set_options(options);
                }
                let plan = match job.plan(&self.tasks) {
                    Some(Ok(plan)) => plan,
                    Some(Err(error)) => return Err(format!("{error:#}")),
                    None => return Err(tr!("document.labels.model_loading_progress")),
                };
                let offset = model_offset(plan, Surface::read(payload));
                document
                    .import_model_with_assets(plan, importing, Pose::at(offset), Some(&assets_root))
                    .map(|imported| {
                        json!({
                            "id": imported.root,
                            "objects": imported.parts,
                            "name": plan.report.name,
                            "summary": plan.report.summary(),
                        })
                    })
            }
            "createReference" => {
                let id = payload.uint("id");
                let name = payload.text("name");
                let class = payload.text("class").and_then(ClassId::from_name);
                match (id, name, class) {
                    (Some(id), Some(name), Some(class)) => document
                        .create_reference(id, name, class)
                        .map(|made| json!({ "created": [made] })),
                    _ => Err(anyhow::anyhow!(
                        "createReference expects an id, a property name and a class"
                    )),
                }
            }
            "extractShader" => match payload.uint("id") {
                Some(id) => document
                    .extract_shader(id)
                    .map(|made| json!({ "created": [made] })),
                None => Err(anyhow::anyhow!("extractShader expects an id")),
            },
            "useAsset" => {
                let path = payload
                    .text("path")
                    .ok_or_else(|| anyhow::anyhow!("useAsset expects a path"))
                    .and_then(|path| {
                        AssetPath::parse(path).map_err(|error| anyhow::anyhow!("{error}"))
                    });
                path.and_then(|path| {
                    let dropped: Vec<InstanceId> = payload.ids("ids");
                    let targets: Vec<InstanceId> = if dropped.is_empty() {
                        document.selection().collect()
                    } else {
                        dropped
                    };
                    let applied = document.use_asset(&assets_root, &path, &targets)?;
                    if !applied.created.is_empty() {
                        document.set_selection(applied.created.iter().copied());
                    }
                    Ok(json!({
                        "changed": applied.changed,
                        "created": applied.created,
                    }))
                })
            }
            "tryOn" => (|| -> anyhow::Result<Value> {
                let text = payload
                    .text("path")
                    .ok_or_else(|| anyhow::anyhow!("tryOn expects a path"))?;
                let path = AssetPath::parse(text).map_err(|error| anyhow::anyhow!("{error}"))?;
                let dropped: Vec<InstanceId> = payload.ids("ids");
                let targets: Vec<InstanceId> = if dropped.is_empty() {
                    document.selection().collect()
                } else {
                    dropped
                };
                if let Some(open) = document.preview() {
                    if open.owner != TRY_ON {
                        return Ok(json!(false));
                    }
                    document.preview_cancel()?;
                }
                let label = document.use_label(text, &targets);
                document.preview_begin(&label, TRY_ON)?;
                let applied = document.preview_apply(true, |document| {
                    document.use_asset(&assets_root, &path, &targets)
                });
                match applied {
                    Ok(applied) => {
                        Ok(json!({ "changed": applied.changed, "created": applied.created }))
                    }
                    Err(_) => {
                        document.preview_cancel()?;
                        Ok(json!(false))
                    }
                }
            })(),
            "tryProperties" => (|| -> anyhow::Result<Value> {
                let sets: Vec<(String, Value)> = payload["sets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|set| {
                        Some((set["name"].as_str()?.to_owned(), set["value"].clone()))
                    })
                    .collect();
                let ids: Vec<InstanceId> = document.selection().collect();
                let Some((first, _)) = sets.first() else {
                    anyhow::bail!("tryProperties expects a property to set");
                };
                if ids.is_empty() {
                    anyhow::bail!("{}", tr!("common.labels.no_selection_label"));
                }
                if let Some(open) = document.preview() {
                    if open.owner != TRY_ON {
                        anyhow::bail!("{} is already in progress", open.label);
                    }
                    document.preview_cancel()?;
                }
                let label = document.set_label(first, &ids);
                document.preview_begin(&label, TRY_ON)?;
                let applied = document.preview_apply(true, |document| {
                    let mut applied = 0usize;
                    let mut last = None;
                    for (name, value) in &sets {
                        let (landed, refused) = properties::set_many(document, &ids, name, value);
                        applied += landed;
                        last = refused.or(last);
                    }
                    match last {
                        Some(error) if applied == 0 => Err(error),
                        _ => Ok(applied),
                    }
                });
                match applied {
                    Ok(applied) => Ok(json!(applied)),
                    Err(error) => {
                        let _ = document.preview_cancel();
                        Err(error)
                    }
                }
            })(),
            "tryOff" => {
                let open = document.preview().is_some_and(|open| open.owner == TRY_ON);
                if !open {
                    Ok(json!(false))
                } else if payload.flag("keep") {
                    document.preview_commit().map(|kept| json!(kept))
                } else {
                    document.preview_cancel().map(|_| json!(false))
                }
            }
            "importFile" => {
                let Some(path) = payload.text("path") else {
                    return Err("importFile expects a path".to_owned());
                };
                let path = std::path::Path::new(path);
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                match asterune_platform::fs::read(path) {
                    Ok(bytes) => {
                        document
                            .import_instances(&bytes, importing, &name)
                            .map(|imported| {
                                json!({
                                    "name": name,
                                    "roots": imported.roots,
                                    "instances": imported.instances,
                                    "into": imported.destinations,
                                })
                            })
                    }
                    Err(error) => Err(anyhow::anyhow!(
                        "{}",
                        tr!(
                            "document.errors.unable_read_path_error",
                            path = path.display().to_string(),
                            error = error.to_string()
                        )
                    )),
                }
            }
            "dropToFloor" => {
                let ids: Vec<InstanceId> = document.selection().collect();
                document.drop_to_floor(&ids).map(|count| json!(count))
            }
            "setSelectionProperty" => {
                let name = payload
                    .text("name")
                    .ok_or_else(|| "setSelectionProperty expects a property name".to_owned())?;
                let value = &payload["value"].clone();
                let ids: Vec<InstanceId> = document.selection().collect();
                if ids.is_empty() {
                    return Err(tr!("common.labels.no_selection_label"));
                }
                let name = name.to_owned();
                let label = document.set_label(&name, &ids);
                let (applied, last) = document.batched(label, |document| {
                    properties::set_many(document, &ids, &name, value)
                });
                if applied == 0 {
                    return Err(match last {
                        Some(error) => format!("{error:#}"),
                        None => tr!(
                            "document.messages.no_selected_instance_property_property",
                            property = name.as_str()
                        ),
                    });
                }
                Ok(json!(applied))
            }
            "setProperty" => {
                let id = payload
                    .uint("id")
                    .ok_or_else(|| "setProperty expects an id".to_owned())?;
                let name = payload
                    .text("name")
                    .ok_or_else(|| "setProperty expects a property name".to_owned())?;
                properties::set(document, id, name, &payload["value"]).map(|()| Value::Null)
            }
            "addComponent" => (|| -> anyhow::Result<Value> {
                let names: Vec<String> = match payload.get("names").and_then(Value::as_array) {
                    Some(names) => names
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                    None => vec![payload.require().text("name")?.to_owned()],
                };
                let ids = attribute_targets(document, payload).map_err(anyhow::Error::msg)?;
                document.batched("Add components", |document| -> anyhow::Result<Value> {
                    let mut things = 0;
                    let mut brought: Vec<String> = Vec::new();
                    for name in &names {
                        let added = document.add_components(&ids, name)?;
                        things = things.max(added.things);
                        brought.extend(
                            added
                                .brought
                                .into_iter()
                                .filter(|kind| !names.contains(kind)),
                        );
                    }
                    Ok(json!({ "added": things, "brought": brought }))
                })
            })(),
            "removeComponent" => (|| -> anyhow::Result<Value> {
                let name = payload.require().text("name")?.to_owned();
                let ids = attribute_targets(document, payload).map_err(anyhow::Error::msg)?;
                match document.remove_components(&ids, &name, payload.flag("withDependents")) {
                    Ok(count) => Ok(json!({ "removed": count })),
                    Err(error) => match error.downcast_ref::<composition::NeededBy>() {
                        Some(needed) => Ok(json!({
                            "neededBy": needed.by,
                            "message": needed.to_string(),
                            "retry": {
                                "command": "removeComponent",
                                "payload": { "name": name, "ids": ids, "withDependents": true },
                            },
                        })),
                        None => Err(error),
                    },
                }
            })(),
            "applyFix" => (|| -> anyhow::Result<Value> {
                use asterune_game_core::instance::composition::{self, Fix};
                let request = payload.require();
                let id = request.uint("id")?;
                let key = request.text("key")?;
                let fix = composition::warnings(document.arena(), id)
                    .into_iter()
                    .find(|warning| warning.key == key)
                    .and_then(|warning| warning.fix)
                    .ok_or_else(|| anyhow::anyhow!("nothing to fix for {key}"))?;
                match fix {
                    Fix::Add(kind) => {
                        document.add_components(&[id], kind.name())?;
                    }
                    Fix::Remove(kind) => {
                        document.remove_components(&[id], kind.name(), true)?;
                    }
                    Fix::Set { prop, value } => document.set_reflected_property(id, prop, value)?,
                }
                Ok(Value::Null)
            })(),
            "resetComponent" => (|| -> anyhow::Result<Value> {
                let name = payload.require().text("name")?.to_owned();
                let ids = attribute_targets(document, payload).map_err(anyhow::Error::msg)?;
                Ok(json!(document.reset_components(&ids, &name)?))
            })(),
            "copyComponents" => (|| -> anyhow::Result<Value> {
                Ok(json!(document.copy_components(&component_rows(payload)?)?))
            })(),
            "cutComponents" => (|| -> anyhow::Result<Value> {
                Ok(json!(document.cut_components(&component_rows(payload)?)?))
            })(),
            "pasteComponents" => (|| -> anyhow::Result<Value> {
                let ids = attribute_targets(document, payload).map_err(anyhow::Error::msg)?;
                paste_components_answer(document, &ids, payload)
            })(),
            "transferComponent" => (|| -> anyhow::Result<Value> {
                let request = payload.require();
                let from = request.uint("from")?;
                let name = request.text("name")?.to_owned();
                let to: Vec<InstanceId> = payload
                    .get("to")
                    .and_then(Value::as_array)
                    .map(|ids| ids.iter().filter_map(Value::as_u64).collect())
                    .unwrap_or_default();
                Ok(json!(document.transfer_component(
                    from,
                    &to,
                    &name,
                    payload.flag("copy")
                )?))
            })(),
            "componentDependents" => (|| -> anyhow::Result<Value> {
                let request = payload.require();
                let id = request.uint("id")?;
                let name = request.text("name")?;
                Ok(json!(document.component_dependents(id, name)))
            })(),
            "newComponent" => (|| -> anyhow::Result<Value> {
                let name = payload.require().text("name")?.to_owned();
                let ids: Vec<InstanceId> = document.selection().collect();
                Ok(json!(document.new_component(&name, &ids)?))
            })(),
            "setAttribute" => (|| -> anyhow::Result<Value> {
                let name = attribute_name(payload).map_err(anyhow::Error::msg)?;
                let ids = attribute_targets(document, payload).map_err(anyhow::Error::msg)?;
                let wire = &payload["value"];
                let value = if payload.flag("colour") {
                    attributes::colour_from_wire(wire)
                } else {
                    attributes::from_wire(wire)
                }
                .filter(|value| attributes::target_exists(document.arena(), value))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "{}",
                        tr!(
                            "document.errors.name_not_editable_value_editor",
                            name = name
                        )
                    )
                })?;
                let changed = if ids.len() == 1 {
                    document.set_attribute(ids[0], &name, value)
                } else {
                    document.batched(document.set_label(&name, &ids), |document| {
                        for id in ids.iter().copied() {
                            document.set_attribute(id, &name, value.clone())?;
                        }
                        Ok(())
                    })
                };
                changed?;
                Ok(json!(ids.len()))
            })(),
            "addAttribute" => (|| -> anyhow::Result<Value> {
                let name = attribute_name(payload).map_err(anyhow::Error::msg)?;
                let ids = attribute_targets(document, payload).map_err(anyhow::Error::msg)?;
                let wire = &payload["value"];
                let value = if payload.flag("colour") {
                    attributes::colour_from_wire(wire)
                } else {
                    attributes::from_wire(wire)
                }
                .filter(|value| attributes::target_exists(document.arena(), value))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "{}",
                        tr!(
                            "document.errors.name_not_editable_value_editor",
                            name = name
                        )
                    )
                })?;
                if ids
                    .iter()
                    .any(|id| document.arena().attribute(*id, &name).is_some())
                {
                    return Err(anyhow::anyhow!(
                        "{}",
                        tr!(
                            "document.messages.attribute_name_already_exists_selection",
                            name = name.as_str()
                        )
                    ));
                }
                if ids.len() == 1 {
                    document.add_attribute(ids[0], &name, value)?;
                } else {
                    document.batched(format!("Add {name}"), |document| -> anyhow::Result<()> {
                        for id in ids.iter().copied() {
                            document.add_attribute(id, &name, value.clone())?;
                        }
                        Ok(())
                    })?;
                }
                Ok(json!(ids.len()))
            })(),
            "removeAttribute" => (|| -> anyhow::Result<Value> {
                let name = attribute_name(payload).map_err(anyhow::Error::msg)?;
                let ids = attribute_targets(document, payload).map_err(anyhow::Error::msg)?;
                let affected = ids
                    .iter()
                    .filter(|id| document.arena().attribute(**id, &name).is_some())
                    .count();
                if affected == 0 {
                    return Err(anyhow::anyhow!(
                        "{}",
                        tr!(
                            "document.errors.attribute_name_not_found_selection",
                            name = name.as_str()
                        )
                    ));
                }
                if ids.len() == 1 {
                    document.remove_attribute(ids[0], &name)?;
                } else {
                    document.batched(
                        format!("Remove {name}"),
                        |document| -> anyhow::Result<()> {
                            for id in ids.iter().copied() {
                                if document.arena().attribute(id, &name).is_some() {
                                    document.remove_attribute(id, &name)?;
                                }
                            }
                            Ok(())
                        },
                    )?;
                }
                Ok(json!(affected))
            })(),
            "insert" => {
                let class = payload
                    .text("class")
                    .ok_or_else(|| "insert expects a class".to_owned())?;
                let class = crate::creatable_classes()
                    .into_iter()
                    .find(|candidate| candidate.name.eq_ignore_ascii_case(class))
                    .ok_or_else(|| {
                        tr!(
                            "document.errors.class_not_creatable_engine_class",
                            class = class
                        )
                    })?;
                let into = document.insert_destination(class.id, parent);
                if into.is_none() {
                    return Err(tr!(
                        "document.errors.cannot_place_class_location_reason",
                        class = class.name,
                        reason = insert::refusal(document.arena(), class.id, parent)
                    ));
                }
                let surface = Surface::read(payload);
                document.batched(format!("Insert {}", class.name), |document| {
                    document.insert_instance(class.id, into).and_then(|id| {
                        if class.id == ClassId::ComponentDefinition {
                            document.prepare_new_definition(id)?;
                        }
                        if class.id == ClassId::System {
                            document.prepare_new_system(id)?;
                        }
                        place(document, id, surface);
                        place_gui(document, id, payload)?;
                        document.set_selection([id]);
                        Ok(json!(id))
                    })
                })
            }
            "core.reset" => {
                let id = payload
                    .uint("id")
                    .or_else(|| document.selection().next())
                    .ok_or_else(|| "core.reset expects a script".to_owned())?;
                document.reset_core_default(id).map(|()| Value::Null)
            }
            "core.restore" => {
                let core_id = payload
                    .text("id")
                    .ok_or_else(|| "core.restore expects the default's id".to_owned())?
                    .to_owned();
                document.restore_core_default(&core_id).map(|id| {
                    document.set_selection([id]);
                    json!(id)
                })
            }
            other if other.starts_with("geometry.") => {
                geometry::command(document, &other["geometry.".len()..], payload)
            }
            other if other.starts_with("curve.") => {
                super::curves::command(document, &other["curve.".len()..], payload)
            }
            other if other.starts_with("water.") => {
                super::terrain_features::command(document, &other["water.".len()..], payload)
            }
            "terrain.stamp" => super::terrain_features::command(document, "stamp", payload),
            other if other.starts_with("uv.") => {
                super::uvs::command(document, &other["uv.".len()..], payload)
            }
            other if other.starts_with("fracture.") => {
                super::fracture::command(document, &other["fracture.".len()..], payload)
            }
            other => {
                return Err(tr!(
                    "document.errors.unknown_document_command_other",
                    other = other
                ));
            }
        };
        let answer = result.map_err(|error| {
            if error.is::<super::terrain_features::Refusal>() {
                return error.to_string();
            }
            let message = tr!(
                "animation.messages.command_failed_problem",
                command = name,
                problem = format!("{error:#}")
            );
            self.push(json!({
                "kind": "output",
                "text": message.clone(),
                "severity": "error",
            }));
            message
        })?;
        self.warn_deleted_users(&deleted_users);
        if name == "transform" {
            if let Some(edits) = payload.array("edits") {
                let mut pending = self.scene.transforms.borrow_mut();
                let arena = document.arena();
                for edit in edits {
                    let Some(id) = edit.uint("id") else {
                        continue;
                    };
                    let bodies = arena.walk_descendants(id).filter(|&each| {
                        arena
                            .object(each)
                            .is_some_and(|object| object.body.is_some())
                    });
                    for each in std::iter::once(id).chain(bodies) {
                        let Some(node) = arena.get(each) else {
                            continue;
                        };
                        let Some(placed) =
                            asterune_game_core::instance::placement::stored_placement(
                                &node.component,
                            )
                        else {
                            continue;
                        };
                        let component = arena.is_object(each).then(|| node.component.clone());
                        pending.insert(
                            each,
                            asterune_game_core::DocumentTransform {
                                id: each,
                                position: placed.position,
                                rotation: placed.rotation,
                                size: placed.size.unwrap_or(glam::Vec3::ZERO),
                                component,
                            },
                        );
                    }
                }
            }
            drop(project);
            self.announce_selection();
            if let Some(event) = self.events.borrow_mut().last_mut() {
                event["transformOnly"] = json!(true);
            }
        } else {
            let external = matches!(name, "undo" | "redo")
                .then(|| document.take_external())
                .flatten();
            drop(project);
            if let Some((token, undone)) = external
                && !self.texture_graph_history_moved(token, undone)
                && !self.bake_history_moved(token, undone)
            {
                self.code_history_moved(token, undone);
            }
            self.announce_document();
            if properties_only && let Some(event) = self.events.borrow_mut().last_mut() {
                event["propertiesOnly"] = json!(true);
            }
        }
        Ok(answer)
    }

    fn edits_object_values_only(&self, command: &str, payload: &Value) -> bool {
        const SHOWN_ON_THE_OBJECT_ONLY: &[&str] = &[
            "Position",
            "Orientation",
            "Rotation",
            "Geometry.Size",
            "Renderable.Visible",
            "Renderable.Color",
            "Renderable.Material",
            "Renderable.Transparency",
            "Renderable.CastShadow",
            "Renderable.Reflectance",
            "Collider.Size",
            "Collider.CanTouch",
            "Collider.CanQuery",
            "Collider.Massless",
            "RigidBody.Mass",
            "RigidBody.GravityScale",
        ];
        let Some(property) = payload.text("name") else {
            return false;
        };
        if !SHOWN_ON_THE_OBJECT_ONLY.contains(&property) {
            return false;
        }
        let project = self.project.borrow();
        let document = project.document();
        let ids: Vec<InstanceId> = match command {
            "setProperty" => payload.uint("id").into_iter().collect(),
            "setSelectionProperty" => document.selection().collect(),
            _ => return false,
        };
        !ids.is_empty()
            && ids.iter().all(|id| {
                document.arena().get(*id).is_some_and(|node| {
                    matches!(
                        node.component,
                        asterune_game_core::instance::InstanceComponent::Object(_)
                    )
                })
            })
    }
}

pub(super) fn model_offset(
    plan: &asterune_mesh_import::ImportPlan,
    surface: Option<Surface>,
) -> glam::Vec3 {
    match surface {
        Some(surface) => {
            let (min, max) = plan.report.bounds;
            let rested = asterune_engine::rest_on_surface(
                surface.point.into(),
                surface.normal.into(),
                max - min,
                surface.snap,
                glam::Vec3::ZERO,
            );
            rested - (min + max) * 0.5
        }
        None => glam::Vec3::ZERO,
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Surface {
    pub(super) point: [f32; 3],
    pub(super) normal: [f32; 3],
    pub(super) snap: f32,
}

impl Surface {
    pub(super) fn read(payload: &Value) -> Option<Self> {
        let surface = payload.get("surface")?;
        Some(Self {
            point: triple(surface.get("point"))?,
            normal: triple(surface.get("normal")).unwrap_or([0.0, 1.0, 0.0]),
            snap: payload.number("snap").unwrap_or_default() as f32,
        })
    }
}

pub(super) fn place(document: &mut StudioDocument, id: InstanceId, surface: Option<Surface>) {
    use crate::document::TransformProperty;

    let Some(surface) = surface else {
        return;
    };
    let Some(object) = document.arena().object(id) else {
        return;
    };
    let projects = object.decal_projector().is_some() && object.renderable.is_none();
    let size = object.size();
    let point = glam::Vec3::from(surface.point);
    let position = if projects {
        point
    } else {
        asterune_engine::rest_on_surface(
            point,
            surface.normal.into(),
            size,
            surface.snap,
            glam::Vec3::ZERO,
        )
    };
    let _ = document.transform(TransformProperty::Position, &[(id, position.to_array())]);
    if projects {
        let normal = glam::Vec3::from(surface.normal)
            .try_normalize()
            .unwrap_or(glam::Vec3::Y);
        let (x, y, z) =
            glam::Quat::from_rotation_arc(glam::Vec3::Y, normal).to_euler(glam::EulerRot::XYZ);
        let _ = document.transform(
            TransformProperty::Rotation,
            &[(id, [x.to_degrees(), y.to_degrees(), z.to_degrees()])],
        );
    }
}

fn triple(value: Option<&Value>) -> Option<[f32; 3]> {
    let array = value?.as_array()?;
    if array.len() != 3 {
        return None;
    }
    let mut out = [0.0f32; 3];
    for (slot, number) in out.iter_mut().zip(array) {
        let number = number.as_f64()? as f32;
        if !number.is_finite() {
            return None;
        }
        *slot = number;
    }
    Some(out)
}

fn remove_rows_answer(
    document: &mut crate::StudioDocument,
    rows: &[(InstanceId, String)],
    with_dependents: bool,
) -> anyhow::Result<Value> {
    match document.remove_component_rows(rows, with_dependents) {
        Ok(count) => Ok(json!(count)),
        Err(error) => match error.downcast_ref::<composition::NeededBy>() {
            Some(needed) => Ok(json!({
                "neededBy": needed.by,
                "message": needed.to_string(),
                "retry": {
                    "command": "removeComponentRows",
                    "payload": {
                        "rows": rows.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
                        "withDependents": true,
                    },
                },
            })),
            None => Err(error),
        },
    }
}

fn paste_components_answer(
    document: &mut crate::StudioDocument,
    ids: &[InstanceId],
    payload: &Value,
) -> anyhow::Result<Value> {
    if let Some(asked) = payload.get("clipboard").and_then(Value::as_u64)
        && asked != document.component_clipboard_revision()
    {
        anyhow::bail!("The copied components changed. Paste again to confirm the new selection");
    }
    match document.paste_components(ids, payload.flag("overwrite")) {
        Ok(count) => Ok(json!({ "pasted": count })),
        Err(error) => match error.downcast_ref::<composition::PasteConflict>() {
            Some(conflict) => Ok(json!({
                "conflict": conflict.existing,
                "component": conflict.name,
                "message": conflict.to_string(),
                "retry": {
                    "command": "pasteComponents",
                    "payload": {
                        "ids": ids,
                        "overwrite": true,
                        "clipboard": document.component_clipboard_revision(),
                    },
                },
            })),
            None => Err(error),
        },
    }
}

fn component_rows(payload: &Value) -> anyhow::Result<Vec<(InstanceId, String)>> {
    payload
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("expects rows: [{{ id, name }}]"))?
        .iter()
        .map(|row| {
            Ok((
                row.get("id")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| anyhow::anyhow!("a row needs an id"))?,
                row.get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("a row needs a component name"))?
                    .to_owned(),
            ))
        })
        .collect()
}

fn place_gui(document: &mut StudioDocument, id: InstanceId, payload: &Value) -> anyhow::Result<()> {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::reflection::Variant;
    let Some(drop) = payload
        .get("guiDrop")
        .and_then(asterune_engine::GuiDrop::from_json)
    else {
        return Ok(());
    };
    let Some(InstanceComponent::GuiObject(component)) =
        document.arena().get(id).map(|node| &node.component)
    else {
        return Ok(());
    };
    let (size, anchor) = (component.size, component.anchor_point);
    if let Some((children, new)) = &drop.order {
        for (child, order) in children {
            document.set_reflected_property(*child, "LayoutOrder", Variant::Int(*order as i64))?;
        }
        return document.set_reflected_property(id, "LayoutOrder", Variant::Int(*new as i64));
    }
    document.set_reflected_property(id, "Position", Variant::UDim2(drop.position(size, anchor)))
}

fn scene_parent(project: &crate::StudioProject) -> Option<InstanceId> {
    let arena = project.document().arena();
    let root = project.files()?.root_uid?;
    arena.find_by_unique_id(root)
}

const TRY_ON: &str = "try-on";
