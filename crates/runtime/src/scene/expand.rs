use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{SceneLink, SceneTemplate, derive_id};
use crate::instance::object::ComponentKind;
use crate::serialize::json::ids::{decode_id, encode_id};
use crate::serialize::json::scene::read_object;
use crate::serialize::json::syntax::{Json, Member, parse};
use crate::serialize::props::{
    ATTRIBUTES_PROP, COMPONENTS_PROP, PropMap, PropRecord, PropVal, SCENE_LINK_PROP,
    SCENE_RAW_PROP, TAGS_PROP, UNIQUE_ID_PROP, encode_unique_id, objects,
};

const OVERRIDE_KEYS: [&str; 10] = [
    "name",
    "order",
    "properties",
    "attributes",
    "tags",
    "components",
    "removeComponents",
    "locked",
    "removed",
    "children",
];

pub(crate) type TemplateOf<'a> = dyn FnMut(&str) -> Result<Arc<SceneTemplate>, String> + 'a;

pub(crate) fn expand(
    records: Vec<PropRecord>,
    template_of: &mut TemplateOf<'_>,
    origin: &str,
    warnings: &mut Vec<String>,
) -> Vec<PropRecord> {
    if !records
        .iter()
        .any(|record| record.props.contains_key(SCENE_RAW_PROP))
    {
        return records;
    }
    let mut out = Vec::with_capacity(records.len());
    for mut record in records {
        let Some(PropVal::String(raw)) = record.props.remove(SCENE_RAW_PROP) else {
            out.push(record);
            continue;
        };
        match instance(&record, &raw, template_of, origin, warnings) {
            Ok(Expanded { records, added }) => {
                out.extend(records);
                out.extend(expand(added, template_of, origin, warnings));
            }
            Err((source, problem)) => {
                warnings.push(format!("{origin}: {}: {problem}", name_of(&record)));
                record.props.insert(
                    SCENE_LINK_PROP,
                    PropVal::String(link_json(&SceneLink {
                        unresolved: Some(raw),
                        ..SceneLink::new(source)
                    })),
                );
                out.push(record);
            }
        }
    }
    out
}

pub(crate) fn link_json(link: &SceneLink) -> String {
    serde_json::to_string(link).expect("a scene link is always writable")
}

fn name_of(record: &PropRecord) -> String {
    match record.props.get("Name") {
        Some(PropVal::String(name)) => name.clone(),
        _ => encode_id(record.id),
    }
}

struct Expanded {
    records: Vec<PropRecord>,
    added: Vec<PropRecord>,
}

fn instance(
    record: &PropRecord,
    raw: &str,
    template_of: &mut TemplateOf<'_>,
    origin: &str,
    warnings: &mut Vec<String>,
) -> Result<Expanded, (String, String)> {
    let object = parse(raw).map_err(|problem| (String::new(), problem.message))?;
    let link = object.get("scene").cloned().unwrap_or(Json::Null);
    let source = link
        .get("source")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned();
    let fail = |problem: String| (source.clone(), problem);
    if !super::is_scene_key(&source) {
        return Err(fail(format!("\"{source}\" is not a scene")));
    }
    let template = template_of(&source).map_err(fail)?;
    let source_root = &template.records[0];
    if source_root.class != record.class {
        return Err(fail(format!(
            "it is a {} and its source, {source}, is a {}",
            record.class, source_root.class
        )));
    }
    let instance = record.id;
    let derived = |uid: u64| {
        if uid == template.root_uid() {
            instance
        } else {
            derive_id(instance, uid)
        }
    };
    let remap = |props: &mut PropMap| {
        for value in props.values_mut() {
            if let PropVal::Ref(Some(target)) = value
                && template.contains(*target)
            {
                *value = PropVal::Ref(Some(derived(*target)));
            }
        }
    };

    let mut records: Vec<PropRecord> = template
        .records
        .iter()
        .map(|from| {
            let id = derived(from.id);
            let mut props = from.props.clone();
            remap(&mut props);
            props.insert(UNIQUE_ID_PROP, PropVal::String(encode_unique_id(id)));
            PropRecord {
                id,
                class: from.class.clone(),
                parent: from.parent.map(derived),
                props,
            }
        })
        .collect();
    let at: HashMap<u64, usize> = template
        .records
        .iter()
        .enumerate()
        .map(|(index, from)| (from.id, index))
        .collect();

    {
        let mut own = object.clone();
        if let Json::Object(members) = &mut own {
            members.retain(|member| !matches!(member.key.as_str(), "scene" | "children"));
        }
        let root = &mut records[0];
        root.parent = record.parent;
        let name = name_of(record);
        root.props = override_props(
            &own,
            &root.props,
            &root.class,
            instance,
            &name,
            record.parent,
        )
        .map_err(fail)?;
        remap(&mut root.props);
        root.props.insert("Name", PropVal::String(name));
        root.props
            .insert(UNIQUE_ID_PROP, PropVal::String(encode_unique_id(instance)));
    }

    let mut removed: HashSet<u64> = HashSet::new();
    let mut added = Vec::new();
    let mut order: HashMap<u64, i64> = HashMap::new();
    let mut stale = Json::object();
    if let Some(overrides) = link.get("overrides") {
        let Json::Object(entries) = overrides else {
            return Err(fail("its overrides are an object".into()));
        };
        for entry in entries {
            let Some(source_uid) = decode_id(&entry.key).filter(|uid| at.contains_key(uid)) else {
                warnings.push(format!(
                    "{origin}: {}: an override names {}, which {source} does not have; it is kept until it is resolved",
                    name_of(record),
                    entry.key
                ));
                stale.push(&entry.key, entry.value.clone());
                continue;
            };
            let Json::Object(members) = &entry.value else {
                return Err(fail(format!("the override of {} is an object", entry.key)));
            };
            if let Some(member) = members
                .iter()
                .find(|member| !OVERRIDE_KEYS.contains(&member.key.as_str()))
            {
                return Err(fail(format!(
                    "the override of {} has an unknown key \"{}\"",
                    entry.key, member.key
                )));
            }
            if entry.value.get("removed") == Some(&Json::Bool(true)) {
                removed.insert(source_uid);
                continue;
            }
            let index = at[&source_uid];
            let target = &mut records[index];
            let name = match entry.value.get("name").and_then(Json::as_str) {
                Some(name) => name.to_owned(),
                None => name_of(target),
            };
            target.props = override_props(
                &entry.value,
                &target.props,
                &target.class,
                target.id,
                &name,
                target.parent,
            )
            .map_err(fail)?;
            remap(&mut target.props);
            if let Some(value) = entry.value.get("order").and_then(Json::as_i64) {
                order.insert(target.id, value);
            }
            if let Some(children) = entry.value.get("children") {
                let items = children
                    .as_array()
                    .ok_or_else(|| fail(format!("the children of {} are a list", entry.key)))?;
                let mut mint = crate::instance::fresh_unique_id;
                for child in crate::serialize::json::scene::ordered_children(items) {
                    let file = crate::serialize::json::read_scene(
                        child,
                        None,
                        Some(target.id),
                        None,
                        &mut mint,
                    )
                    .map_err(|error| fail(error.to_string()))?;
                    if let Some(value) = child.get("order").and_then(Json::as_i64)
                        && let Some(first) = file.instances.first()
                    {
                        order.insert(first.record.id, value);
                    }
                    added.extend(file.instances.into_iter().map(|read| read.record));
                }
            }
        }
    }
    let mut link = SceneLink::new(source.clone());
    if stale != Json::object() {
        link.stale = Some(stale.to_compact());
    }
    records[0]
        .props
        .insert(SCENE_LINK_PROP, PropVal::String(link_json(&link)));

    if !removed.is_empty() {
        let mut gone: HashSet<u64> = HashSet::new();
        for (index, from) in template.records.iter().enumerate() {
            if index > 0
                && (removed.contains(&from.id)
                    || from.parent.is_some_and(|parent| gone.contains(&parent)))
            {
                gone.insert(from.id);
            }
        }
        let gone_ids: HashSet<u64> = gone.iter().map(|uid| derived(*uid)).collect();
        records.retain(|record| !gone_ids.contains(&record.id));
        added.retain(|record| {
            let kept = record
                .parent
                .is_none_or(|parent| !gone_ids.contains(&parent));
            if !kept {
                warnings.push(format!(
                    "{origin}: {}: {} was added under a node the instance removes; it is dropped",
                    name_of(record),
                    encode_id(record.id)
                ));
            }
            kept
        });
    }
    if !order.is_empty() {
        records = reordered(records, &order);
    }
    Ok(Expanded { records, added })
}

fn reordered(records: Vec<PropRecord>, order: &HashMap<u64, i64>) -> Vec<PropRecord> {
    let mut children: HashMap<u64, Vec<usize>> = HashMap::new();
    for (index, record) in records.iter().enumerate().skip(1) {
        if let Some(parent) = record.parent {
            children.entry(parent).or_default().push(index);
        }
    }
    for list in children.values_mut() {
        list.sort_by_key(|index| order.get(&records[*index].id).copied().unwrap_or(i64::MAX));
    }
    let mut sequence = Vec::with_capacity(records.len());
    let mut stack = vec![0usize];
    while let Some(index) = stack.pop() {
        sequence.push(index);
        if let Some(list) = children.get(&records[index].id) {
            stack.extend(list.iter().rev().copied());
        }
    }
    let mut slots: Vec<Option<PropRecord>> = records.into_iter().map(Some).collect();
    sequence
        .into_iter()
        .filter_map(|index| slots[index].take())
        .collect()
}

pub(crate) fn override_props(
    entry: &Json,
    baseline: &PropMap,
    class: &str,
    id: u64,
    name: &str,
    parent: Option<u64>,
) -> Result<PropMap, String> {
    let mut base = baseline.clone();
    if entry.get("attributes").is_some() {
        base.remove(ATTRIBUTES_PROP);
    }
    if entry.get("tags").is_some() {
        base.remove(TAGS_PROP);
    }
    if let Some(Json::Object(blocks)) = entry.get("components") {
        for block in blocks {
            match ComponentKind::from_saved_key(&block.key) {
                Some(kind) => {
                    clear_builtin(&mut base, kind);
                    base.extend(objects::builtin_defaults(kind));
                }
                None => {
                    base.remove(COMPONENTS_PROP);
                }
            }
        }
    }
    let mut object = Json::object();
    object.push("class", Json::string(class));
    object.push("id", Json::String(encode_id(id)));
    if entry.get("name").is_none() {
        object.push("name", Json::string(name));
    }
    if let Json::Object(members) = entry {
        for member in members {
            if matches!(
                member.key.as_str(),
                "class" | "id" | "removed" | "children" | "removeComponents" | "scene"
            ) {
                continue;
            }
            if let Json::Object(out) = &mut object {
                out.push(Member {
                    key: member.key.clone(),
                    value: member.value.clone(),
                    line: member.line,
                });
            }
        }
    }
    let mut mint = || id;
    let read = read_object(&object, Some(name), parent, Some(&base), &mut mint, 1)
        .map_err(|error| error.to_string())?;
    let mut props = read.record.props;
    if let Some(removals) = entry.get("removeComponents") {
        let items = removals
            .as_array()
            .ok_or("removeComponents is a list of component names")?;
        for item in items {
            let key = item
                .as_str()
                .ok_or("removeComponents is a list of component names")?;
            match ComponentKind::from_saved_key(key) {
                Some(kind) => clear_builtin(&mut props, kind),
                None => remove_custom(&mut props, key),
            }
        }
    }
    Ok(props)
}

fn clear_builtin(props: &mut PropMap, kind: ComponentKind) {
    props.remove(objects::presence(kind));
    for spec in objects::FIELDS.iter().filter(|spec| spec.kind == kind) {
        props.remove(spec.prop);
    }
}

fn remove_custom(props: &mut PropMap, name: &str) {
    let Some(PropVal::String(json)) = props.get(COMPONENTS_PROP) else {
        return;
    };
    let Ok(mut map) = serde_json::from_str::<
        std::collections::BTreeMap<String, Box<serde_json::value::RawValue>>,
    >(json) else {
        return;
    };
    map.remove(name);
    if map.is_empty() {
        props.remove(COMPONENTS_PROP);
    } else {
        props.insert(
            COMPONENTS_PROP,
            PropVal::String(serde_json::to_string(&map).expect("components are writable")),
        );
    }
}
