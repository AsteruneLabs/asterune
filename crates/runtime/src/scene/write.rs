use std::collections::{BTreeMap, HashMap};

use super::{SceneLink, SceneTemplate, source_id};
use crate::instance::{ClassId, InstanceArena, InstanceId};
use crate::serialize::json::ids::encode_id;
use crate::serialize::json::scene::{
    SceneFileError, instance_object, order_matters, sibling_key, with_children,
};
use crate::serialize::json::syntax::{Json, parse};
use crate::serialize::json::unique_prop_record;
use crate::serialize::props::{PropMap, PropRecord, PropVal, objects};

pub(crate) trait InstanceSink {
    fn blob(
        &mut self,
        kind: crate::blobs::BlobKind,
        bytes: &std::sync::Arc<[u8]>,
    ) -> crate::blobs::BlobHash;
    fn added(&mut self, id: InstanceId) -> Result<Json, SceneFileError>;
}

pub(crate) fn instance_json(
    arena: &InstanceArena,
    root: InstanceId,
    link: &SceneLink,
    template: &SceneTemplate,
    implicit_name: Option<&str>,
    unique_of: &dyn Fn(InstanceId) -> Option<u64>,
    sink: &mut dyn InstanceSink,
) -> Result<Json, SceneFileError> {
    let missing = |id: InstanceId| SceneFileError {
        line: 0,
        message: format!(
            "{} has no unique id to be written with",
            arena.full_name(id).unwrap_or_default()
        ),
    };
    let instance = unique_of(root).ok_or_else(|| missing(root))?;
    let to_source = |uid: u64| -> Option<u64> {
        if uid == instance {
            return Some(template.root_uid());
        }
        let source = source_id(instance, uid);
        template.contains(source).then_some(source)
    };
    let template_unique = |id: InstanceId| template.arena.unique_id(id);
    let live_record = |id: InstanceId| -> Result<PropRecord, SceneFileError> {
        let mut record = unique_prop_record(arena, id, unique_of).ok_or_else(|| missing(id))?;
        for value in record.props.values_mut() {
            if let PropVal::Ref(Some(target)) = value
                && let Some(source) = to_source(*target)
            {
                *value = PropVal::Ref(Some(source));
            }
        }
        Ok(record)
    };
    let source_record = |uid: u64| -> Option<PropRecord> {
        template
            .node(uid)
            .and_then(|node| unique_prop_record(&template.arena, node, &template_unique))
    };

    let root_source = source_record(template.root_uid()).ok_or_else(|| missing(root))?;
    let mut object = instance_object(
        &live_record(root)?,
        implicit_name,
        Some(&baseline_of(&root_source)),
        &mut |kind, bytes| sink.blob(kind, bytes),
    )?;
    let source_object = instance_object(&root_source, implicit_name, None, &mut |kind, bytes| {
        sink.blob(kind, bytes)
    })?;
    keep_differences(&mut object, &source_object, implicit_name.is_none());

    let mut overrides: BTreeMap<u64, Json> = BTreeMap::new();
    let mut added_under: BTreeMap<u64, Vec<Json>> = BTreeMap::new();
    let mut root_children: Vec<Json> = Vec::new();
    let mut stack: Vec<(InstanceId, u64)> = vec![(root, template.root_uid())];
    while let Some((node, source)) = stack.pop() {
        let children: Vec<InstanceId> = arena
            .children(node)
            .into_iter()
            .filter(|child| arena.get(*child).is_some_and(|node| node.archivable))
            .collect();
        let mut matched: HashMap<u64, InstanceId> = HashMap::new();
        let mut sequence: Vec<Option<u64>> = Vec::with_capacity(children.len());
        for child in &children {
            let source_child = unique_of(*child)
                .and_then(to_source)
                .filter(|uid| template.children_of(source).contains(uid))
                .filter(|uid| !matched.contains_key(uid));
            if let Some(uid) = source_child {
                matched.insert(uid, *child);
            }
            sequence.push(source_child);
        }
        let ordered = order_matters(
            children
                .iter()
                .filter_map(|child| arena.get(*child).map(|node| node.class)),
        ) && {
            let kept: Vec<u64> = sequence.iter().flatten().copied().collect();
            let wanted: Vec<u64> = template
                .children_of(source)
                .iter()
                .copied()
                .filter(|uid| matched.contains_key(uid))
                .collect();
            kept != wanted || sequence.iter().any(Option::is_none)
        };
        for (index, (child, source_child)) in children.iter().zip(&sequence).enumerate() {
            match source_child {
                Some(uid) => {
                    let Some(source_node) = source_record(*uid) else {
                        continue;
                    };
                    let mut entry = override_entry(&live_record(*child)?, &source_node, sink)?;
                    if ordered {
                        entry.push("order", Json::int(index as i64));
                    }
                    if entry != Json::object() {
                        overrides.insert(*uid, entry);
                    }
                    stack.push((*child, *uid));
                }
                None => {
                    let mut whole = sink.added(*child)?;
                    if ordered {
                        insert_after_name(&mut whole, "order", Json::int(index as i64));
                    }
                    if node == root {
                        root_children.push(whole);
                    } else {
                        added_under.entry(source).or_default().push(whole);
                    }
                }
            }
        }
        for uid in template.children_of(source) {
            if !matched.contains_key(uid) {
                overrides.insert(*uid, {
                    let mut entry = Json::object();
                    entry.push("removed", Json::Bool(true));
                    entry
                });
            }
        }
    }
    for (uid, mut children) in added_under {
        children.sort_by_cached_key(|child| sibling_key(child, None));
        let entry = overrides.entry(uid).or_insert_with(Json::object);
        entry.push("children", Json::Array(children));
    }

    let mut scene = Json::object();
    scene.push("source", Json::string(link.source.clone()));
    let mut entries: Vec<(String, Json)> = overrides
        .into_iter()
        .map(|(uid, entry)| (encode_id(uid), entry))
        .collect();
    if let Some(stale) = link.stale.as_deref().and_then(|raw| parse(raw).ok())
        && let Json::Object(members) = stale
    {
        for member in members {
            if !entries.iter().any(|(key, _)| *key == member.key) {
                entries.push((member.key, member.value));
            }
        }
    }
    if !entries.is_empty() {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out = Json::object();
        for (key, entry) in entries {
            out.push(&key, entry);
        }
        scene.push("overrides", out);
    }
    insert_before(&mut object, "locked", "scene", scene);
    root_children.sort_by_cached_key(|child| sibling_key(child, None));
    Ok(with_children(object, root_children))
}

fn baseline_of(source: &PropRecord) -> PropMap {
    let mut baseline = source.props.clone();
    for name in crate::serialize::json::schema::SPECIAL_PROPS {
        baseline.remove(name);
    }
    if source.class == ClassId::Object.name() || is_component_host(&source.class) {
        baseline.retain(|codec, _| !objects::is_builtin_prop(codec));
    }
    baseline
}

fn is_component_host(class: &str) -> bool {
    ClassId::from_name(class).is_some_and(|class| {
        crate::serialize::json::scene::hosts_gui_components(class)
            || crate::serialize::json::scene::environment_host(class).is_some()
    })
}

fn override_entry(
    live: &PropRecord,
    source: &PropRecord,
    sink: &mut dyn InstanceSink,
) -> Result<Json, SceneFileError> {
    let mut object = instance_object(
        live,
        None,
        Some(&baseline_of(source)),
        &mut |kind, bytes| sink.blob(kind, bytes),
    )?;
    let source_object = instance_object(source, None, None, &mut |kind, bytes| {
        sink.blob(kind, bytes)
    })?;
    keep_differences(&mut object, &source_object, false);
    if let Json::Object(members) = &mut object {
        members.retain(|member| member.key != "class" && member.key != "id");
    }
    Ok(object)
}

fn keep_differences(object: &mut Json, source: &Json, keep_name: bool) {
    let Json::Object(members) = object else {
        return;
    };
    let had = |key: &str| members.iter().any(|member| member.key == key);
    let had_attributes = had("attributes");
    let had_tags = had("tags");
    let had_locked = had("locked");
    let live_blocks = component_blocks(
        members
            .iter()
            .find(|member| member.key == "components")
            .map(|member| &member.value),
    );
    let source_name = source.get("name");
    members.retain(|member| match member.key.as_str() {
        "name" => keep_name || Some(&member.value) != source_name,
        "attributes" | "tags" | "locked" => source.get(&member.key) != Some(&member.value),
        "components" => false,
        _ => true,
    });
    let source_blocks = component_blocks(source.get("components"));
    let custom = |blocks: &[(String, Json)]| -> Vec<(String, Json)> {
        blocks
            .iter()
            .filter(|(key, _)| !key.starts_with('@'))
            .cloned()
            .collect()
    };
    let custom_differs = custom(&live_blocks) != custom(&source_blocks);
    let mut blocks = Json::object();
    for (key, value) in &live_blocks {
        let builtin = key.starts_with('@');
        let same = source_blocks
            .iter()
            .any(|(other, other_value)| other == key && other_value == value);
        if (builtin && !same) || (!builtin && custom_differs) {
            blocks.push(key, value.clone());
        }
    }
    let removed: Vec<Json> = source_blocks
        .iter()
        .filter(|(key, _)| !live_blocks.iter().any(|(other, _)| other == key))
        .map(|(key, _)| Json::string(key.clone()))
        .collect();
    let empty = |value: Option<&Json>| value.is_none_or(is_empty);
    let mut tail: Vec<(&str, Json)> = Vec::new();
    if !had_attributes && !empty(source.get("attributes")) {
        tail.push(("attributes", Json::object()));
    }
    if !had_tags && !empty(source.get("tags")) {
        tail.push(("tags", Json::Array(Vec::new())));
    }
    if blocks != Json::object() {
        tail.push(("components", blocks));
    }
    if !removed.is_empty() {
        tail.push(("removeComponents", Json::Array(removed)));
    }
    if !had_locked && source.get("locked") == Some(&Json::Bool(true)) {
        tail.push(("locked", Json::Bool(false)));
    }
    for (key, value) in tail {
        insert_before(object, "locked", key, value);
    }
}

fn component_blocks(components: Option<&Json>) -> Vec<(String, Json)> {
    match components {
        Some(Json::Object(blocks)) => blocks
            .iter()
            .map(|block| (block.key.clone(), block.value.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

fn is_empty(value: &Json) -> bool {
    match value {
        Json::Object(members) => members.is_empty(),
        Json::Array(items) => items.is_empty(),
        _ => false,
    }
}

fn insert_where(
    object: &mut Json,
    before: impl Fn(&crate::serialize::json::syntax::Member) -> bool,
    key: &str,
    value: Json,
) {
    if let Json::Object(members) = object {
        let at = members.iter().position(before).unwrap_or(members.len());
        members.insert(
            at,
            crate::serialize::json::syntax::Member {
                key: key.to_owned(),
                value,
                line: 0,
            },
        );
    }
}

fn insert_before(object: &mut Json, before: &str, key: &str, value: Json) {
    insert_where(object, |member| member.key == before, key, value);
}

fn insert_after_name(object: &mut Json, key: &str, value: Json) {
    if let Json::Object(members) = object {
        members.retain(|member| member.key != key);
    }
    insert_where(
        object,
        |member| !matches!(member.key.as_str(), "class" | "id" | "name"),
        key,
        value,
    );
}
