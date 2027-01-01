use std::collections::HashSet;

use asterune_game_core::Payload;
use asterune_game_core::inspect::{self, Command};
use asterune_game_core::instance::ecs::FieldValue;
use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_game_core::reflection::{Variant, slots};
use serde_json::{Value, json};

use super::{StudioHost, TreeRow, insert, properties, rows, unknown_method};
use crate::i18n::tr;

impl StudioHost {
    pub(super) fn live_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        let process = payload.text("process");
        match method {
            "live.state" => {
                let mut playtest = self.playtest.borrow_mut();
                for refusal in playtest.take_live_refusals() {
                    self.push(json!({
                        "kind": "output",
                        "text": tr!("playtest.live.refused", reason = refusal),
                        "severity": "warning",
                        "source": "Play",
                    }));
                }
                let mut state = playtest.live_state(process);
                state["running"] = playtest.is_running().into();
                Ok(state)
            }
            "live.views" => Ok(self.playtest.borrow().views_json()),
            "live.command" => {
                let command = inspect::parse(payload).map_err(|error| error.to_string())?;
                if !matches!(
                    command,
                    Command::Pause
                        | Command::Resume
                        | Command::Step { .. }
                        | Command::Speed(_)
                        | Command::Snapshot
                        | Command::Live { .. }
                        | Command::UnloadScene { .. }
                        | Command::ReloadScene { .. }
                        | Command::Watch { .. }
                        | Command::Solo { .. }
                        | Command::ScrubCamera { .. }
                ) {
                    return Err("edits go through live.set".to_owned());
                }
                let mut playtest = self.playtest.borrow_mut();
                let label = self.live_target(&mut playtest, process)?;
                playtest.send_inspect(Some(&label), &command);
                Ok(Value::Null)
            }
            "live.search" => {
                let query = payload.text("query").unwrap_or_default();
                Ok(self.live_search(process, query))
            }
            "live.tree" => {
                let open: HashSet<InstanceId> = payload.ids("open").into_iter().collect();
                Ok(self.live_tree(process, &open, payload.text("known")))
            }
            "live.properties" => {
                let Some(id) = payload.uint("id") else {
                    return Ok(json!({ "groups": [] }));
                };
                let mut playtest = self.playtest.borrow_mut();
                let Some(mirror) = playtest.live_mirror(process) else {
                    return Ok(json!({ "groups": [], "frame": Value::Null }));
                };
                let exists = mirror.document.arena().get(id).is_some();
                Ok(json!({
                    "groups": properties::groups(&mirror.document, Some(id), None),
                    "frame": mirror.frame,
                    "gone": !exists,
                }))
            }
            "live.subject" => {
                let mut playtest = self.playtest.borrow_mut();
                let Some(mirror) = playtest.live_mirror(process) else {
                    return Ok(Value::Null);
                };
                let ids = payload.ids("ids");
                Ok(super::subject(&mirror.document, &ids))
            }
            "live.set" => {
                let id = payload.uint("id").ok_or("live.set takes an id")?;
                let name = payload.text("name").ok_or("live.set takes a name")?;
                let value = payload.get("value").cloned().unwrap_or(Value::Null);
                self.live_set(process, payload.uint("generation"), id, name, &value)
            }
            "live.path" => {
                let id = payload.uint("id").ok_or("live.path takes an id")?;
                let mut playtest = self.playtest.borrow_mut();
                let Some(mirror) = playtest.live_mirror(process) else {
                    return Ok(Value::Null);
                };
                Ok(json!(mirror.document.arena().full_name(id)))
            }
            other => Err(unknown_method(other)),
        }
    }

    pub(super) fn fresh_live_world(&self, process: Option<&str>, edit: bool) -> Result<(), String> {
        let mut playtest = self.playtest.borrow_mut();
        let label = self.live_target(&mut playtest, process)?;
        if edit && playtest.live_mirror(Some(&label)).is_some() {
            return Ok(());
        }
        if playtest.fresh_mirror(&label, LIVE_PATIENCE) {
            return Ok(());
        }
        if edit {
            return Ok(());
        }
        Err(tr!("playtest.live.no_answer", process = label.as_str()))
    }

    fn live_target(
        &self,
        playtest: &mut crate::playtest::PlaySupervisor,
        process: Option<&str>,
    ) -> Result<String, String> {
        if !playtest.is_running() {
            return Err(tr!("playtest.errors.not_running"));
        }
        if !playtest.inspected() {
            return Err(tr!("playtest.live.not_inspected"));
        }
        let label = match process {
            Some(label) => label.to_owned(),
            None => playtest
                .main_label()
                .ok_or_else(|| tr!("playtest.errors.not_running"))?,
        };
        if label == "Server" {
            return Err(tr!("playtest.live.server_not_held"));
        }
        if !playtest.inspectable(&label) {
            return Err(format!("{label} is not running"));
        }
        Ok(label)
    }

    fn live_search(&self, process: Option<&str>, query: &str) -> Value {
        let mut playtest = self.playtest.borrow_mut();
        let Some(mirror) = playtest.live_mirror(process) else {
            return json!({ "rows": [], "more": false });
        };
        let needle = query.to_lowercase();
        let arena = mirror.document.arena();
        let root = mirror.document.root();
        let mut rows = Vec::new();
        let mut more = false;
        let mut stack = vec![root];
        while let Some(parent) = stack.pop() {
            for &id in arena.child_ids(parent).iter().rev() {
                stack.push(id);
            }
            if parent == root {
                continue;
            }
            let Some(node) = arena.get(parent) else {
                continue;
            };
            if needle.is_empty() || !node.name.to_lowercase().contains(&needle) {
                continue;
            }
            if rows.len() == LIVE_SEARCH_ROWS {
                more = true;
                break;
            }
            rows.push(json!({
                "id": parent,
                "name": node.name,
                "class": node.class.name(),
                "path": arena.full_name(parent),
            }));
        }
        json!({ "rows": rows, "more": more, "frame": mirror.frame })
    }

    fn live_tree(
        &self,
        process: Option<&str>,
        open: &HashSet<InstanceId>,
        known: Option<&str>,
    ) -> Value {
        let mut playtest = self.playtest.borrow_mut();
        let Some(mirror) = playtest.live_mirror(process) else {
            return json!({ "rows": [], "frame": Value::Null, "key": "" });
        };
        let frame = mirror.frame;
        let document = &mirror.document;
        let arena = document.arena();
        let root = document.root();
        let mut rows: Vec<TreeRow> = Vec::new();
        let mut stack: Vec<(InstanceId, usize, usize)> = vec![(root, 0, 0)];
        while let Some((parent, depth, next)) = stack.pop() {
            let children = arena.child_ids(parent);
            let Some(&id) = children.get(next) else {
                continue;
            };
            stack.push((parent, depth, next + 1));
            let Some(node) = arena.get(id) else {
                continue;
            };
            let count = arena.child_ids(id).len();
            if parent == root && !insert::authored_service(node.class) && count == 0 {
                continue;
            }
            let expanded = (count > 0).then(|| open.contains(&id));
            rows.push(TreeRow {
                id,
                name: node.name.clone(),
                class: node.class.name(),
                depth,
                children: count,
                expanded,
                shared: false,
                linked: false,
                package_link: false,
                in_linked: false,
                added: false,
                dimmed: false,
                beside: None,
                broken: false,
                error: None,
                entities: asterune_game_core::entities::authored_count(arena, node.id),
                icon: asterune_game_core::instance::composition::icon(arena, id)
                    .map(|(icon, _)| icon),
                tint: asterune_game_core::instance::composition::icon(arena, id)
                    .map(|(_, tint)| tint),
                detail: None,
                facet: None,
            });
            if expanded == Some(true) {
                stack.push((id, depth + 1, 0));
            }
        }
        drop(playtest);
        let key = rows::key(&rows);
        let mut sent = self.live_tree_sent.borrow_mut();
        let previous = sent
            .as_ref()
            .filter(|(sent_key, _)| known == Some(sent_key.as_str()))
            .map(|(_, rows)| rows.as_slice());
        let mut answer = match previous {
            Some(_) if known == Some(key.as_str()) => json!({ "key": key, "same": true }),
            Some(previous) => {
                json!({ "key": key, "plan": rows::plan(previous, &rows, |row| row.id, TreeRow::json) })
            }
            None => {
                json!({ "key": key, "rows": rows.iter().map(TreeRow::json).collect::<Vec<_>>() })
            }
        };
        answer["frame"] = frame.into();
        *sent = Some((key, rows));
        answer
    }

    fn live_set(
        &self,
        process: Option<&str>,
        generation: Option<u64>,
        id: InstanceId,
        name: &str,
        value: &Value,
    ) -> Result<Value, String> {
        let mut playtest = self.playtest.borrow_mut();
        let label = self.live_target(&mut playtest, process)?;
        let mirror = playtest
            .live_mirror(Some(&label))
            .ok_or_else(|| tr!("playtest.live.no_snapshot"))?;
        if generation.is_some_and(|generation| generation != mirror.generation) {
            return Err(tr!("playtest.live.restarted"));
        }
        if mirror.document.arena().get(id).is_none() {
            return Err(tr!("playtest.live.gone"));
        }
        if name == TAGS {
            let mut tags: Vec<String> = value
                .as_array()
                .ok_or("Tags takes a list of tags")?
                .iter()
                .map(|tag| tag.as_str().map(str::to_owned).ok_or("a tag is text"))
                .collect::<Result<_, _>>()?;
            tags.sort();
            tags.dedup();
            if tags.iter().any(String::is_empty) {
                return Err("a tag cannot be empty".to_owned());
            }
            let mut had = mirror.document.arena().tags(id);
            had.sort();
            if had == tags {
                return Ok(json!({ "sent": 0 }));
            }
            mirror
                .document
                .edit("Tags", |arena| {
                    for tag in had.iter().filter(|tag| !tags.contains(tag)) {
                        arena.remove_tag(id, tag)?;
                    }
                    for tag in tags.iter().filter(|tag| !had.contains(tag)) {
                        arena.add_tag(id, tag)?;
                    }
                    Ok(())
                })
                .map_err(|error| format!("{error:#}"))?;
            playtest.send_inspect(Some(&label), &Command::SetTags { id, tags });
            return Ok(json!({ "sent": 1 }));
        }
        if name == "MaterialVariant" && value.as_str() == Some(properties::NEW_VARIANT) {
            return Err(tr!("playtest.live.new_variant"));
        }
        let before = Facets::of(mirror.document.arena(), id);
        if let Some(attribute) = name.strip_prefix(ATTRIBUTE) {
            let typed = match value {
                Value::Null => Variant::Nil,
                value => super::attributes::from_wire(value)
                    .ok_or_else(|| format!("{attribute}: not an attribute value"))?,
            };
            mirror
                .document
                .set_attribute(id, attribute, typed)
                .map_err(|error| format!("{error:#}"))?;
        } else {
            properties::set(&mut mirror.document, id, name, value)
                .map_err(|error| format!("{error:#}"))?;
        }
        let commands = before.changes(&Facets::of(mirror.document.arena(), id), id);
        let sent = commands.len();
        for command in &commands {
            playtest.send_inspect(Some(&label), command);
        }
        Ok(json!({ "sent": sent }))
    }
}

const ATTRIBUTE: &str = "attribute:";
const TAGS: &str = "Tags";
const LIVE_SEARCH_ROWS: usize = 500;
const LIVE_PATIENCE: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_secs(3);

struct Facets {
    properties: Vec<(&'static str, Variant)>,
    components: Vec<(String, Vec<(String, FieldValue)>)>,
    attributes: std::collections::BTreeMap<String, Variant>,
}

impl Facets {
    fn of(arena: &InstanceArena, id: InstanceId) -> Self {
        let components = arena
            .component_keys_of(id)
            .into_iter()
            .filter_map(|key| {
                let def = arena.components().definition(key)?;
                let values = arena.component_values(id, key)?;
                Some((
                    def.name.clone(),
                    def.fields
                        .iter()
                        .map(|field| field.name.clone())
                        .zip(values)
                        .collect(),
                ))
            })
            .collect();
        Self {
            properties: slots(arena, id)
                .into_iter()
                .map(|slot| (slot.name, slot.value))
                .collect(),
            components,
            attributes: arena.attributes(id),
        }
    }

    fn changes(&self, after: &Facets, id: InstanceId) -> Vec<Command> {
        let mut commands = Vec::new();
        let values: Vec<(String, Variant)> = after
            .properties
            .iter()
            .filter(|(name, value)| {
                self.properties
                    .iter()
                    .find(|(was, _)| was == name)
                    .is_none_or(|(_, was)| was != value)
            })
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect();
        if !values.is_empty() {
            commands.push(Command::Set { id, values });
        }
        for (component, fields) in &after.components {
            let was = self
                .components
                .iter()
                .find(|(name, _)| name == component)
                .map(|(_, fields)| fields);
            for (field, value) in fields {
                let same = was
                    .is_some_and(|was| was.iter().any(|(name, old)| name == field && old == value));
                if !same {
                    commands.push(Command::SetComponent {
                        id,
                        component: component.clone(),
                        field: field.clone(),
                        value: value.clone(),
                    });
                }
            }
        }
        for (name, value) in &after.attributes {
            if self.attributes.get(name) != Some(value) {
                commands.push(Command::SetAttribute {
                    id,
                    name: name.clone(),
                    value: Some(value.clone()),
                });
            }
        }
        for name in self.attributes.keys() {
            if !after.attributes.contains_key(name) {
                commands.push(Command::SetAttribute {
                    id,
                    name: name.clone(),
                    value: None,
                });
            }
        }
        commands
    }
}
