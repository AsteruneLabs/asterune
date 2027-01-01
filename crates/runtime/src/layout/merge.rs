use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::serialize::json::syntax::Member;
use crate::serialize::json::{Json, parse, print};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub instance: String,
    pub field: String,
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
}

#[derive(Debug)]
pub struct Merged {
    pub text: String,
    pub conflicts: Vec<Conflict>,
}

const BY_MEMBER: [&str; 2] = ["properties", "attributes"];

const ORDER: [&str; 10] = [
    "class",
    "id",
    "name",
    "order",
    "properties",
    "attributes",
    "tags",
    "components",
    "scene",
    "locked",
];

#[derive(Clone)]
struct Node {
    parent: Option<String>,
    members: BTreeMap<String, Json>,
    position: usize,
}

fn text(value: &Json) -> String {
    print(value)
}

fn same(a: Option<&Json>, b: Option<&Json>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => text(a) == text(b),
        _ => false,
    }
}

fn flatten(value: &Json) -> (Option<String>, HashMap<String, Node>) {
    fn walk(
        value: &Json,
        parent: Option<String>,
        path: String,
        position: usize,
        nodes: &mut HashMap<String, Node>,
    ) -> String {
        let key = match value.get("id") {
            Some(Json::String(id)) => id.clone(),
            _ => format!("~{path}"),
        };
        let members = value
            .members()
            .iter()
            .filter(|member| member.key != "children")
            .map(|member| (member.key.clone(), member.value.clone()))
            .collect();
        nodes.insert(
            key.clone(),
            Node {
                parent,
                members,
                position,
            },
        );
        if let Some(Json::Array(children)) = value.get("children") {
            for (index, child) in children.iter().enumerate() {
                let name = match child.get("name") {
                    Some(Json::String(name)) => name.as_str(),
                    _ => "",
                };
                walk(
                    child,
                    Some(key.clone()),
                    format!("{path}/{name}"),
                    index,
                    nodes,
                );
            }
        }
        key
    }
    let mut nodes = HashMap::new();
    if !matches!(value, Json::Object(_)) {
        return (None, nodes);
    }
    let root = walk(value, None, String::new(), 0, &mut nodes);
    (Some(root), nodes)
}

fn three<'a>(
    base: Option<&'a Json>,
    ours: Option<&'a Json>,
    theirs: Option<&'a Json>,
) -> (Option<&'a Json>, bool) {
    if same(ours, theirs) || same(theirs, base) {
        (ours, false)
    } else if same(ours, base) {
        (theirs, false)
    } else {
        (ours, true)
    }
}

pub fn merge(base: &str, ours: &str, theirs: &str) -> Result<Merged, String> {
    let parse_side = |name: &str, text: &str| -> Result<Json, String> {
        if text.trim().is_empty() {
            return Ok(Json::Object(Vec::new()));
        }
        parse(text).map_err(|error| format!("{name}: {error}"))
    };
    let ours_text = ours;
    let (base_root, base) = flatten(&parse_side("base", base)?);
    let (ours_root, ours) = flatten(&parse_side("ours", ours)?);
    let (theirs_root, theirs) = flatten(&parse_side("theirs", theirs)?);
    let mut conflicts = Vec::new();
    let mut merged: HashMap<String, Node> = HashMap::new();
    let ids: BTreeSet<&String> = base
        .keys()
        .chain(ours.keys())
        .chain(theirs.keys())
        .collect();
    for id in ids {
        let (b, o, t) = (base.get(id), ours.get(id), theirs.get(id));
        let node = match (b, o, t) {
            (None, Some(o), None) => Some(o.clone()),
            (None, None, Some(t)) => Some(t.clone()),
            (_, None, None) => None,
            (Some(b), None, Some(t)) => {
                if same_node(b, t) {
                    None
                } else {
                    conflicts.push(Conflict {
                        instance: id.clone(),
                        field: "deleted".into(),
                        base: Some("present".into()),
                        ours: None,
                        theirs: Some("changed".into()),
                    });
                    None
                }
            }
            (Some(b), Some(o), None) => {
                if same_node(b, o) {
                    None
                } else {
                    conflicts.push(Conflict {
                        instance: id.clone(),
                        field: "deleted".into(),
                        base: Some("present".into()),
                        ours: Some("changed".into()),
                        theirs: None,
                    });
                    Some(o.clone())
                }
            }
            (b, Some(o), Some(t)) => Some(merge_node(id, b, o, t, &mut conflicts)),
        };
        if let Some(node) = node {
            merged.insert(id.clone(), node);
        }
    }
    loop {
        let orphans: Vec<(String, String)> = merged
            .iter()
            .filter_map(|(id, node)| {
                let parent = node.parent.as_ref()?;
                (!merged.contains_key(parent)).then(|| (id.clone(), parent.clone()))
            })
            .collect();
        if orphans.is_empty() {
            break;
        }
        for (id, parent) in orphans {
            if let Some(node) = ours
                .get(&parent)
                .or_else(|| theirs.get(&parent))
                .or_else(|| base.get(&parent))
            {
                conflicts.push(Conflict {
                    instance: parent.clone(),
                    field: "deleted".into(),
                    base: None,
                    ours: None,
                    theirs: Some(format!("holds {id}")),
                });
                merged.insert(parent, node.clone());
            } else {
                merged.remove(&id);
            }
        }
    }
    let mut roots: Vec<&String> = merged
        .iter()
        .filter(|(_, node)| node.parent.is_none())
        .map(|(id, _)| id)
        .collect();
    roots.sort();
    if roots.len() > 1 {
        let kept = ours_root
            .as_ref()
            .filter(|root| merged.contains_key(*root))
            .unwrap_or(roots[0]);
        let conflicts = roots
            .iter()
            .filter(|root| **root != kept)
            .map(|root| Conflict {
                instance: (*root).clone(),
                field: "root".into(),
                base: base_root.clone(),
                ours: Some(kept.clone()),
                theirs: Some((*root).clone()),
            })
            .collect();
        return Ok(Merged {
            text: ours_text.to_owned(),
            conflicts,
        });
    }
    let root = [ours_root, theirs_root, base_root]
        .into_iter()
        .flatten()
        .find(|root| merged.contains_key(root));
    let text = match root {
        Some(root) => {
            reattach(&root, &mut merged, &ours, &mut conflicts);
            print(&build(&root, &merged))
        }
        None => String::new(),
    };
    conflicts.sort_by(|a, b| (&a.instance, &a.field).cmp(&(&b.instance, &b.field)));
    conflicts.dedup();
    Ok(Merged { text, conflicts })
}

fn reattach(
    root: &str,
    merged: &mut HashMap<String, Node>,
    ours: &HashMap<String, Node>,
    conflicts: &mut Vec<Conflict>,
) {
    loop {
        let mut reachable: BTreeSet<&str> = BTreeSet::new();
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for (id, node) in merged.iter() {
            if let Some(parent) = &node.parent {
                children
                    .entry(parent.as_str())
                    .or_default()
                    .push(id.as_str());
            }
        }
        let mut stack = vec![root];
        while let Some(at) = stack.pop() {
            if reachable.insert(at) {
                stack.extend(children.get(at).into_iter().flatten().copied());
            }
        }
        let mut stray: Vec<String> = merged
            .keys()
            .filter(|id| !reachable.contains(id.as_str()))
            .cloned()
            .collect();
        if stray.is_empty() {
            return;
        }
        stray.sort();
        let mut moved = false;
        for id in &stray {
            let Some(ours_parent) = ours.get(id).and_then(|node| node.parent.clone()) else {
                continue;
            };
            if ours_parent == *id || !merged.contains_key(&ours_parent) {
                continue;
            }
            let node = merged.get_mut(id).expect("a merged instance");
            if node.parent.as_ref() != Some(&ours_parent) {
                conflicts.push(Conflict {
                    instance: id.clone(),
                    field: "parent".into(),
                    base: None,
                    ours: Some(ours_parent.clone()),
                    theirs: node.parent.clone(),
                });
                node.parent = Some(ours_parent);
                moved = true;
            }
        }
        if !moved {
            let id = &stray[0];
            let node = merged.get_mut(id).expect("a merged instance");
            conflicts.push(Conflict {
                instance: id.clone(),
                field: "parent".into(),
                base: None,
                ours: Some(root.to_owned()),
                theirs: node.parent.clone(),
            });
            node.parent = Some(root.to_owned());
        }
    }
}

fn same_node(a: &Node, b: &Node) -> bool {
    a.parent == b.parent
        && a.members.len() == b.members.len()
        && a.members
            .iter()
            .all(|(key, value)| same(Some(value), b.members.get(key)))
}

fn merge_node(
    id: &str,
    base: Option<&Node>,
    ours: &Node,
    theirs: &Node,
    conflicts: &mut Vec<Conflict>,
) -> Node {
    let parent = {
        let b = base.and_then(|base| base.parent.clone());
        if ours.parent == theirs.parent || theirs.parent == b {
            ours.parent.clone()
        } else if ours.parent == b {
            theirs.parent.clone()
        } else {
            conflicts.push(Conflict {
                instance: id.to_owned(),
                field: "parent".into(),
                base: b,
                ours: ours.parent.clone(),
                theirs: theirs.parent.clone(),
            });
            ours.parent.clone()
        }
    };
    let empty = BTreeMap::new();
    let base_members = base.map_or(&empty, |base| &base.members);
    let keys: BTreeSet<&String> = base_members
        .keys()
        .chain(ours.members.keys())
        .chain(theirs.members.keys())
        .collect();
    let mut members = BTreeMap::new();
    for key in keys {
        let (b, o, t) = (
            base_members.get(key),
            ours.members.get(key),
            theirs.members.get(key),
        );
        if BY_MEMBER.contains(&key.as_str()) {
            if let Some(value) = merge_object(id, key, b, o, t, conflicts) {
                members.insert(key.clone(), value);
            }
            continue;
        }
        let (value, conflict) = three(b, o, t);
        if conflict {
            conflicts.push(conflict_of(id, key, b, o, t));
        }
        if let Some(value) = value {
            members.insert(key.clone(), value.clone());
        }
    }
    Node {
        parent,
        members,
        position: ours.position,
    }
}

fn merge_object(
    id: &str,
    field: &str,
    base: Option<&Json>,
    ours: Option<&Json>,
    theirs: Option<&Json>,
    conflicts: &mut Vec<Conflict>,
) -> Option<Json> {
    let members = |value: Option<&Json>| -> BTreeMap<String, Json> {
        value
            .map(|value| {
                value
                    .members()
                    .iter()
                    .map(|member| (member.key.clone(), member.value.clone()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let (b, o, t) = (members(base), members(ours), members(theirs));
    let keys: BTreeSet<&String> = b.keys().chain(o.keys()).chain(t.keys()).collect();
    let mut out = Vec::new();
    for key in keys {
        let (value, conflict) = three(b.get(key), o.get(key), t.get(key));
        if conflict {
            conflicts.push(conflict_of(
                id,
                &format!("{field}.{key}"),
                b.get(key),
                o.get(key),
                t.get(key),
            ));
        }
        if let Some(value) = value {
            out.push(Member {
                key: key.clone(),
                value: value.clone(),
                line: 0,
            });
        }
    }
    (!out.is_empty()).then_some(Json::Object(out))
}

fn conflict_of(
    id: &str,
    field: &str,
    b: Option<&Json>,
    o: Option<&Json>,
    t: Option<&Json>,
) -> Conflict {
    let show = |value: Option<&Json>| value.map(|value| text(value).trim_end().to_owned());
    Conflict {
        instance: id.to_owned(),
        field: field.to_owned(),
        base: show(b),
        ours: show(o),
        theirs: show(t),
    }
}

fn build(root: &str, nodes: &HashMap<String, Node>) -> Json {
    let node = &nodes[root];
    let mut members: Vec<Member> = Vec::new();
    for key in ORDER {
        if let Some(value) = node.members.get(key) {
            members.push(Member {
                key: key.to_owned(),
                value: value.clone(),
                line: 0,
            });
        }
    }
    for (key, value) in &node.members {
        if !ORDER.contains(&key.as_str()) {
            members.push(Member {
                key: key.clone(),
                value: value.clone(),
                line: 0,
            });
        }
    }
    let mut children: Vec<(&String, &Node)> = nodes
        .iter()
        .filter(|(_, child)| child.parent.as_deref() == Some(root))
        .collect();
    let order = |node: &Node| match node.members.get("order") {
        Some(Json::Number(number)) => number.parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    };
    let name = |node: &Node| match node.members.get("name") {
        Some(Json::String(name)) => name.to_lowercase(),
        _ => String::new(),
    };
    children.sort_by(|(a_id, a), (b_id, b)| {
        order(a)
            .total_cmp(&order(b))
            .then_with(|| name(a).cmp(&name(b)))
            .then_with(|| a.position.cmp(&b.position))
            .then_with(|| a_id.cmp(b_id))
    });
    if !children.is_empty() {
        members.push(Member {
            key: "children".into(),
            value: Json::Array(children.iter().map(|(id, _)| build(id, nodes)).collect()),
            line: 0,
        });
    }
    Json::Object(members)
}

pub fn conflicts_json(conflicts: &[Conflict]) -> String {
    let list: Vec<serde_json::Value> = conflicts
        .iter()
        .map(|conflict| {
            serde_json::json!({
                "instance": conflict.instance,
                "field": conflict.field,
                "base": conflict.base,
                "ours": conflict.ours,
                "theirs": conflict.theirs,
            })
        })
        .collect();
    let mut text =
        serde_json::to_string_pretty(&serde_json::json!({ "kept": "ours", "conflicts": list }))
            .expect("plain JSON");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"{
	"class": "Model",
	"id": "aaaaaaaaaaaaa",
	"children": [
		{ "class": "Part", "id": "bbbbbbbbbbbbb", "name": "Door", "properties": { "Anchored": true, "Size": [4, 8, 1] } },
		{ "class": "Part", "id": "ccccccccccccc", "name": "Wall", "properties": { "Size": [10, 8, 1] } }
	]
}"#;

    #[test]
    fn edits_to_different_properties_and_instances_merge() {
        let ours = BASE.replace("[4, 8, 1]", "[4, 9, 1]");
        let theirs = BASE
            .replace("\"Anchored\": true", "\"Anchored\": false")
            .replace("[10, 8, 1]", "[12, 8, 1]");
        let merged = merge(BASE, &ours, &theirs).unwrap();
        assert!(merged.conflicts.is_empty(), "{:?}", merged.conflicts);
        assert!(merged.text.contains("[4, 9, 1]"), "{}", merged.text);
        assert!(merged.text.contains("\"Anchored\": false"));
        assert!(merged.text.contains("[12, 8, 1]"));
    }

    #[test]
    fn property_conflict_reports_and_preserves_local_value() {
        let ours = BASE.replace("[4, 8, 1]", "[4, 9, 1]");
        let theirs = BASE.replace("[4, 8, 1]", "[4, 7, 1]");
        let merged = merge(BASE, &ours, &theirs).unwrap();
        assert_eq!(merged.conflicts.len(), 1);
        assert_eq!(merged.conflicts[0].field, "properties.Size");
        assert_eq!(merged.conflicts[0].instance, "bbbbbbbbbbbbb");
        assert!(merged.text.contains("[4, 9, 1]"));
        assert!(parse(&merged.text).is_ok(), "a file Studio can open");
    }

    const SIBLINGS: &str = r#"{
	"class": "Model",
	"id": "aaaaaaaaaaaaa",
	"children": [
		{ "class": "Model", "id": "bbbbbbbbbbbbb", "name": "A" },
		{ "class": "Model", "id": "ccccccccccccc", "name": "B" }
	]
}"#;

    fn ids_in(text: &str) -> BTreeSet<String> {
        let (_, nodes) = flatten(&parse(text).unwrap());
        nodes.into_keys().collect()
    }

    #[test]
    fn cyclic_move_preserves_all_instances() {
        let ours = r#"{
	"class": "Model",
	"id": "aaaaaaaaaaaaa",
	"children": [
		{ "class": "Model", "id": "ccccccccccccc", "name": "B", "children": [
			{ "class": "Model", "id": "bbbbbbbbbbbbb", "name": "A" }
		] }
	]
}"#;
        let theirs = r#"{
	"class": "Model",
	"id": "aaaaaaaaaaaaa",
	"children": [
		{ "class": "Model", "id": "bbbbbbbbbbbbb", "name": "A", "children": [
			{ "class": "Model", "id": "ccccccccccccc", "name": "B" }
		] }
	]
}"#;
        let merged = merge(SIBLINGS, ours, theirs).unwrap();
        assert_eq!(ids_in(&merged.text), ids_in(SIBLINGS), "{}", merged.text);
        assert!(
            merged.conflicts.iter().any(|c| c.field == "parent"),
            "{:?}",
            merged.conflicts
        );
        let (_, nodes) = flatten(&parse(&merged.text).unwrap());
        assert_eq!(
            nodes["bbbbbbbbbbbbb"].parent.as_deref(),
            Some("ccccccccccccc")
        );
    }

    #[test]
    fn duplicate_root_path_reports_conflict() {
        let ours = r#"{ "class": "Part", "id": "ddddddddddddd" }"#;
        let theirs = r#"{ "class": "Part", "id": "eeeeeeeeeeeee" }"#;
        let merged = merge("", ours, theirs).unwrap();
        assert_eq!(merged.text, ours, "ours is left as it is");
        assert_eq!(merged.conflicts.len(), 1);
        assert_eq!(merged.conflicts[0].field, "root");
        assert_eq!(merged.conflicts[0].instance, "eeeeeeeeeeeee");
    }

    #[test]
    fn added_and_removed_instances_merge() {
        let ours = BASE.replace(
            "\n\t]",
            ",\n\t\t{ \"class\": \"Part\", \"id\": \"ddddddddddddd\", \"name\": \"Lamp\" }\n\t]",
        );
        let theirs = r#"{
	"class": "Model",
	"id": "aaaaaaaaaaaaa",
	"children": [
		{ "class": "Part", "id": "bbbbbbbbbbbbb", "name": "Door", "properties": { "Anchored": true, "Size": [4, 8, 1] } }
	]
}"#;
        let merged = merge(BASE, &ours, theirs).unwrap();
        assert!(merged.conflicts.is_empty(), "{:?}", merged.conflicts);
        assert!(merged.text.contains("Lamp"));
        assert!(!merged.text.contains("Wall"));
        let door = merged.text.find("Door").unwrap();
        let lamp = merged.text.find("Lamp").unwrap();
        assert!(door < lamp, "children by name");
    }
}
