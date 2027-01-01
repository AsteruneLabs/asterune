use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_game_core::{Payload, api};
use serde_json::{Value, json};

use super::method::{DocumentMethod as Method, Permission};
use crate::host::{StudioHost, attributes, mcp, properties};
use crate::plugins::Loaded;

fn locator(arena: &InstanceArena, id: InstanceId) -> Value {
    let mut steps = Vec::new();
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        let Some(node) = arena.get(current) else {
            break;
        };
        let Some(parent) = node.parent else {
            break;
        };
        let index = arena
            .get(parent)
            .map(|parent| {
                parent
                    .children
                    .iter()
                    .take_while(|sibling| **sibling != current)
                    .filter(|sibling| {
                        arena
                            .get(**sibling)
                            .is_some_and(|other| other.name == node.name)
                    })
                    .count()
            })
            .unwrap_or(0);
        steps.push(json!([node.name, index]));
        cursor = Some(parent);
    }
    steps.reverse();
    Value::Array(steps)
}

fn locate(arena: &InstanceArena, root: InstanceId, steps: &[Value]) -> Option<InstanceId> {
    let mut cursor = root;
    for step in steps {
        let name = step.get(0)?.as_str()?;
        let index = step.get(1)?.as_u64()? as usize;
        cursor = arena
            .get(cursor)?
            .children
            .iter()
            .copied()
            .filter(|child| arena.get(*child).is_some_and(|node| node.name == name))
            .nth(index)?;
    }
    Some(cursor)
}

fn node_json(arena: &InstanceArena, id: InstanceId) -> Value {
    match arena.get(id) {
        Some(node) => json!({
            "id": id,
            "name": node.name,
            "class": node.class.name(),
            "parent": node.parent,
            "children": node.children.len(),
            "locator": locator(arena, id),
        }),
        None => Value::Null,
    }
}

impl StudioHost {
    pub(super) fn plugin_document(
        &self,
        id: &str,
        loaded: &Loaded,
        method: Method,
        payload: &Value,
    ) -> Result<Value, String> {
        match method {
            Method::Revision => {
                let project = self.project.borrow();
                let document = project.document();
                Ok(json!({
                    "revision": format!("{}:{}", document.load_token(), document.revision()),
                }))
            }
            Method::Root => {
                let project = self.project.borrow();
                let document = project.document();
                let arena = document.arena();
                let root = document.root();
                Ok(json!({ "root": node_json(arena, root) }))
            }
            Method::Nodes => {
                let project = self.project.borrow();
                let arena = project.document().arena();
                Ok(Value::Array(
                    payload
                        .ids("ids")
                        .into_iter()
                        .map(|id| node_json(arena, id))
                        .collect(),
                ))
            }
            Method::Relocate => {
                let project = self.project.borrow();
                let document = project.document();
                let arena = document.arena();
                let refs = payload.array("refs").cloned().unwrap_or_default();
                Ok(Value::Array(
                    refs.iter()
                        .map(|reference| {
                            let steps = reference.array("locator").cloned().unwrap_or_default();
                            let kept = reference.uint("id").filter(|id| {
                                arena.get(*id).is_some()
                                    && Value::Array(steps.clone()) == locator(arena, *id)
                            });
                            match kept.or_else(|| locate(arena, document.root(), &steps)) {
                                Some(id) => node_json(arena, id),
                                None => Value::Null,
                            }
                        })
                        .collect(),
                ))
            }
            Method::Children | Method::Descendants => {
                let id = payload
                    .uint("id")
                    .ok_or("Instance ID required to list child or descendant nodes")?;
                let project = self.project.borrow();
                let arena = project.document().arena();
                let ids = if method == Method::Children {
                    arena.children(id)
                } else {
                    arena.descendants(id)
                };
                Ok(Value::Array(
                    ids.into_iter().map(|id| node_json(arena, id)).collect(),
                ))
            }
            Method::Properties => {
                let id = payload
                    .uint("id")
                    .ok_or("Instance ID required to read properties")?;
                let project = self.project.borrow();
                let document = project.document();
                if document.arena().get(id).is_none() {
                    return Err(format!("Instance {id} is missing from the scene"));
                }
                let groups = properties::groups(document, Some(id), None);
                let mut rows = Vec::new();
                for group in groups.as_array().into_iter().flatten() {
                    for row in group.array("properties").into_iter().flatten() {
                        let mut row = row.clone();
                        row["group"] = group["name"].clone();
                        rows.push(row);
                    }
                }
                Ok(Value::Array(rows))
            }
            Method::Attributes => {
                let id = payload
                    .uint("id")
                    .ok_or("Instance ID required to read attributes")?;
                let project = self.project.borrow();
                Ok(attributes::rows(project.document(), id))
            }
            Method::Find => {
                let path = payload.text("path").unwrap_or_default();
                let project = self.project.borrow();
                let arena = project.document().arena();
                let found = arena
                    .iter()
                    .find(|node| arena.full_name(node.id).as_deref() == Some(path))
                    .map(|node| node.id);
                Ok(found.map_or(Value::Null, |id| node_json(arena, id)))
            }
            Method::Query => Ok(self.plugin_query(payload)),
            Method::Edit => {
                let edit: mcp::EditRequest = asterune_luau_contract::decode_request(payload)?;
                if edit
                    .operations
                    .iter()
                    .any(mcp::EditOperation::touches_source)
                {
                    Permission::Scripts.check(&loaded.permissions, &loaded.name)?;
                }
                let label = edit.label.as_deref().unwrap_or("Plugin edit");
                let label = format!("{label} ({})", loaded.name);
                let merge = (payload.flag("merge")).then(|| format!("plugin:{id}:{label}"));
                let result = {
                    let mut project = self.project.borrow_mut();
                    mcp::edit_keyed(
                        project.document_mut(),
                        &label,
                        edit.operations,
                        edit.select,
                        merge,
                    )
                }
                .map_err(|error| format!("{error:#}"))?;
                self.announce_document();
                serde_json::to_value(result).map_err(|error| error.to_string())
            }
            Method::Begin => {
                let label = payload.text("label").unwrap_or("Plugin edit");
                let label = format!("{label} ({})", loaded.name);
                let serial = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .preview_begin(&label, id)
                    .map_err(|error| format!("{error:#}"))?;
                self.announce_document();
                Ok(json!({ "session": serial }))
            }
            Method::Preview => {
                self.own_session(id, payload)?;
                let edit: mcp::EditRequest = asterune_luau_contract::decode_request(payload)?;
                if edit
                    .operations
                    .iter()
                    .any(mcp::EditOperation::touches_source)
                {
                    Permission::Scripts.check(&loaded.permissions, &loaded.name)?;
                }
                let replace = payload.flag("replace");
                let result = {
                    let mut project = self.project.borrow_mut();
                    project.document_mut().preview_apply(replace, |document| {
                        mcp::edit_keyed(document, "Preview", edit.operations, edit.select, None)
                    })
                }
                .map_err(|error| format!("{error:#}"))?;
                self.announce_document();
                serde_json::to_value(result).map_err(|error| error.to_string())
            }
            Method::Commit | Method::Cancel => {
                self.own_session(id, payload)?;
                let changed = {
                    let mut project = self.project.borrow_mut();
                    let document = project.document_mut();
                    if method == Method::Commit {
                        document.preview_commit()
                    } else {
                        document.preview_cancel()
                    }
                }
                .map_err(|error| format!("{error:#}"))?;
                self.announce_document();
                Ok(json!(changed))
            }
            Method::Session => Ok(self.session_state(Some(id))),
            Method::Execute => {
                let label = payload.text("label").unwrap_or("Plugin script");
                let label = format!("{label} ({})", loaded.name);
                let code = payload.text("code").unwrap_or_default();
                let result = {
                    let mut project = self.project.borrow_mut();
                    mcp::execute(
                        project.document_mut(),
                        &json!({ "label": label, "code": code }),
                    )
                }
                .map_err(|error| format!("{error:#}"))?;
                self.announce_document();
                serde_json::to_value(result).map_err(|error| error.to_string())
            }
            Method::Source => self.dispatch("document.source", payload),
            Method::SelectionGet => {
                let project = self.project.borrow();
                let document = project.document();
                let arena = document.arena();
                Ok(Value::Array(
                    document
                        .selection()
                        .map(|id| node_json(arena, id))
                        .collect(),
                ))
            }
            Method::SelectionSet => {
                let ids: Vec<InstanceId> = {
                    let project = self.project.borrow();
                    let arena = project.document().arena();
                    payload
                        .ids("ids")
                        .into_iter()
                        .filter(|id| arena.get(*id).is_some())
                        .collect()
                };
                self.select_ids(ids);
                Ok(Value::Null)
            }
        }
    }

    pub(super) fn plugin_changes(&self, since: &str) -> Value {
        self.project.borrow_mut().document_mut().follow_changes();
        let project = self.project.borrow();
        let document = project.document();
        let revision = format!("{}:{}", document.load_token(), document.revision());
        let seen = since
            .split_once(':')
            .filter(|(load, _)| load.parse::<u64>().ok() == Some(document.load_token()))
            .and_then(|(_, revision)| revision.parse::<u64>().ok());
        let records = seen.and_then(|seen| document.changes_since(seen));
        match records {
            Some(records) => json!({
                "revision": revision,
                "records": records
                    .iter()
                    .map(|record| {
                        let mut entry = record.set.to_json();
                        entry["revision"] =
                            json!(format!("{}:{}", document.load_token(), record.revision));
                        entry["kind"] = json!(record.kind.name());
                        entry["label"] = json!(record.label);
                        entry
                    })
                    .collect::<Vec<_>>(),
            }),
            None => json!({ "revision": revision, "reset": true }),
        }
    }

    fn own_session(&self, owner: &str, payload: &Value) -> Result<(), String> {
        let serial = payload.uint("session");
        let project = self.project.borrow();
        match project.document().preview() {
            Some(open) if open.owner == owner && Some(open.serial) == serial => Ok(()),
            _ => Err("This edit session has ended".to_owned()),
        }
    }

    pub(super) fn session_state(&self, owner: Option<&str>) -> Value {
        let project = self.project.borrow();
        let document = project.document();
        let visible = |who: &str| owner.is_none_or(|owner| owner == who);
        json!({
            "open": document.preview().filter(|open| visible(&open.owner)).map(|open| json!({
                "session": open.serial,
                "owner": open.owner,
                "label": open.label,
            })),
            "ended": document.preview_end().filter(|end| visible(&end.owner)).map(|end| json!({
                "session": end.serial,
                "owner": end.owner,
                "reason": end.reason,
            })),
        })
    }

    pub(in crate::host) fn cancel_session(&self, owner: Option<&str>, reason: &str) -> bool {
        let cancelled = {
            let mut project = self.project.borrow_mut();
            let document = project.document_mut();
            match document.preview() {
                Some(open) if owner.is_none_or(|owner| owner == open.owner) => {
                    document.preview_cancel_because(reason).unwrap_or(false)
                }
                _ => false,
            }
        };
        if cancelled {
            self.announce_document();
        }
        cancelled
    }

    fn plugin_query(&self, payload: &Value) -> Value {
        let class = payload.text("class");
        let name = payload.text("name").map(str::to_lowercase);
        let tag = payload.text("tag");
        let under = payload.uint("under");
        let limit = payload
            .uint("limit")
            .map_or(5000, |limit| limit.min(50_000)) as usize;
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let mut hidden = std::collections::HashSet::new();
        let mut stack = document.core_defaults();
        while let Some(id) = stack.pop() {
            if hidden.insert(id) {
                stack.extend(arena.children(id));
            }
        }
        let candidates: Vec<InstanceId> = match under {
            Some(under) => arena.descendants(under),
            None => arena.iter().map(|node| node.id).collect(),
        };
        let mut rows = Vec::new();
        for id in candidates {
            if rows.len() >= limit {
                break;
            }
            if hidden.contains(&id) {
                continue;
            }
            let Some(node) = arena.get(id) else { continue };
            if class.is_some_and(|class| !api::is_a(node.class.name(), class)) {
                continue;
            }
            if name
                .as_deref()
                .is_some_and(|name| !node.name.to_lowercase().contains(name))
            {
                continue;
            }
            if tag.is_some_and(|tag| !node.tags.contains(tag)) {
                continue;
            }
            rows.push(node_json(arena, id));
        }
        Value::Array(rows)
    }
}
