use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use anyhow::{Result, anyhow, bail};
use asterune_game_core::{Payload, api, project_settings};
use asterune_luau_lang::api as definitions;
use serde_json::{Map, Value, json};

mod declared;

const KINDS: [&str; 5] = ["classes", "dataTypes", "enums", "globals", "types"];
const BASE: &str = "Instance";
const FOUND: usize = 40;

fn engine() -> &'static Value {
    static API: OnceLock<Value> = OnceLock::new();
    API.get_or_init(|| {
        let mut api =
            serde_json::from_str(definitions::API_JSON).expect("committed engine API JSON");
        add_declared(&mut api);
        api
    })
}

fn add_declared(api: &mut Value) {
    let mut types: Vec<Value> = Vec::new();
    for text in [
        definitions::ASTRA_DEFINITIONS,
        definitions::ENGINE_PRELUDE,
        definitions::ENGINE_DEFINITIONS,
    ] {
        for declared in declared::read(text) {
            let mut entry = declared.entry;
            let name = entry["name"].as_str().unwrap_or_default().to_owned();
            if name.starts_with("StudioHost") {
                continue;
            }
            let known = |kind: &str| {
                api[kind]
                    .as_array()
                    .and_then(|entries| entries.iter().position(|entry| entry["name"] == *name))
            };
            match declared.form {
                declared::Form::Type => {
                    if known("classes").or_else(|| known("dataTypes")).is_none() {
                        describe_settings(&name, &mut entry);
                        types.push(entry);
                    }
                }
                declared::Form::Global => {
                    let Some(at) = known("globals") else {
                        continue;
                    };
                    let global = &mut api["globals"][at];
                    for field in ["members", "summary"] {
                        if !entry[field].is_null() {
                            global[field] = entry[field].take();
                        }
                    }
                }
            }
        }
    }
    types.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    api["types"] = Value::Array(types);
}

fn describe_settings(name: &str, entry: &mut Value) {
    let Some(category) = name.strip_prefix("Settings") else {
        return;
    };
    for member in entry["members"].as_array_mut().into_iter().flatten() {
        let id = format!("{category}.{}", member["name"].as_str().unwrap_or_default());
        if let Some((_, spec)) = project_settings::find(&id) {
            member["summary"] = json!(format!("Settings.{id}. {}", spec.docs));
        }
    }
}

fn entries(kind: &str) -> Result<&'static [Value]> {
    engine()[kind]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| anyhow!("API kind {kind} unavailable"))
}

pub(super) fn answer(
    args: &Value,
    rust: bool,
    creatable: impl FnOnce() -> Vec<&'static str>,
) -> Result<Value> {
    if let Some(query) = args.text("query") {
        return search(
            query,
            args.text("kind"),
            args.uint("offset").unwrap_or(0) as usize,
            args.uint("limit").map_or(FOUND, |limit| limit as usize),
        );
    }
    let kind = args.text("kind").unwrap_or("classes");
    let entries = entries(kind)?;
    let Some(name) = args.text("name") else {
        let mut list = json!({ "kind": kind, "names": names(entries) });
        if kind == "classes" {
            list["creatable"] = json!(creatable());
        }
        return Ok(list);
    };
    let entry = entries
        .iter()
        .find(|entry| entry["name"] == name)
        .ok_or_else(|| {
            let elsewhere: Vec<&str> = KINDS
                .into_iter()
                .filter(|other| {
                    engine()[*other]
                        .as_array()
                        .is_some_and(|entries| entries.iter().any(|entry| entry["name"] == name))
                })
                .collect();
            if elsewhere.is_empty() {
                anyhow!("unknown {kind} API entry {name}: try query")
            } else {
                anyhow!("{name} is not in {kind}: it is in {}", elsewhere.join(", "))
            }
        })?;
    if let Some(member) = args.text("member") {
        return one_member(kind, entry, member, rust);
    }
    let mut shown = Map::new();
    for (field, value) in entry.as_object().into_iter().flatten() {
        match field.as_str() {
            "members" => {}
            "constructors" => {
                shown.insert(field.clone(), signatures(value, |_| true));
            }
            "items" => {
                let items = value.as_array().into_iter().flatten().filter_map(|item| {
                    Some((item["name"].as_str()?.to_owned(), item["value"].clone()))
                });
                shown.insert(field.clone(), Value::Object(items.collect()));
            }
            _ => {
                shown.insert(field.clone(), value.clone());
            }
        }
    }
    if entry["members"].is_array() {
        let common = common_members(kind, name);
        let own = |member: &Value| !common.contains(&signature(member));
        for (group, of) in [
            ("properties", "property"),
            ("methods", "method"),
            ("events", "event"),
        ] {
            let of = signatures(&entry["members"], |member| {
                member["kind"] == of && own(member)
            });
            if of.as_array().is_some_and(|of| !of.is_empty()) {
                shown.insert(group.into(), of);
            }
        }
        if kind == "globals" {
            shown.remove("fields");
        }
        if !common.is_empty() {
            shown.insert("inherits".into(), json!(format!("every member of {BASE}")));
        }
        if kind == "classes" {
            shown.extend(placement(name));
            if rust {
                shown.insert("rust".into(), rust_spellings(name, own));
            }
        }
    }
    Ok(Value::Object(shown))
}

fn names(entries: &[Value]) -> Vec<&str> {
    entries
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect()
}

fn common_members(kind: &str, name: &str) -> &'static HashSet<String> {
    static COMMON: OnceLock<HashSet<String>> = OnceLock::new();
    static NONE: OnceLock<HashSet<String>> = OnceLock::new();
    if kind != "classes" || name == BASE {
        return NONE.get_or_init(HashSet::new);
    }
    COMMON.get_or_init(|| {
        let base = entries(kind)
            .into_iter()
            .flatten()
            .find(|entry| entry["name"] == BASE);
        base.into_iter().flat_map(listed).map(signature).collect()
    })
}

fn listed(entry: &Value) -> impl Iterator<Item = &Value> {
    ["constructors", "members", "items"]
        .into_iter()
        .filter_map(|field| entry[field].as_array())
        .flatten()
}

fn signatures(members: &Value, wanted: impl Fn(&Value) -> bool) -> Value {
    members
        .as_array()
        .into_iter()
        .flatten()
        .filter(|member| wanted(member))
        .map(signature)
        .collect()
}

fn signature(member: &Value) -> String {
    let text = |field: &str| member[field].as_str();
    let mut line = text("name").unwrap_or_default().to_owned();
    if let Some(call) = text("call") {
        line.push_str(call);
    } else if text("kind") == Some("property") {
        line.push_str(&format!(": {}", text("valueType").unwrap_or("any")));
        if let Some(default) = text("default") {
            line.push_str(&format!(" = {default}"));
        }
    } else {
        let parameters: Vec<String> = member["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|parameter| {
                let of = parameter["type"].as_str().unwrap_or("any");
                match parameter["name"].as_str() {
                    Some(name) => format!("{name}: {of}"),
                    None => of.to_owned(),
                }
            })
            .collect();
        line.push_str(&format!("({})", parameters.join(", ")));
        if let Some(returns) = text("returns") {
            line.push_str(&format!(" -> {returns}"));
        }
    }
    let mut limits = Vec::new();
    if text("kind") == Some("property") && member["readOnly"] == true {
        limits.push("read-only");
    }
    if member["deprecated"] == true {
        limits.push("deprecated");
    }
    limits.extend(text("security").filter(|security| *security != "None"));
    if !limits.is_empty() {
        line.push_str(&format!(" [{}]", limits.join(", ")));
    }
    if let Some(summary) = text("summary") {
        line.push_str(&format!(" — {summary}"));
    }
    line
}

fn one_member(kind: &str, entry: &Value, member: &str, rust: bool) -> Result<Value> {
    let owner = entry["name"].as_str().unwrap_or_default();
    let found: Vec<&Value> = listed(entry)
        .filter(|held| held["name"] == member)
        .collect();
    if found.is_empty() {
        let wanted = member.to_lowercase();
        let near: Vec<&str> = listed(entry)
            .filter_map(|held| held["name"].as_str())
            .filter(|name| name.to_lowercase().contains(&wanted))
            .take(8)
            .collect();
        if near.is_empty() {
            bail!("{owner} has no member {member}: try query");
        }
        bail!("{owner} has no member {member}; it has {}", near.join(", "));
    }
    let mut shown = json!({ "name": owner, "member": found });
    if rust && kind == "classes" {
        shown["rust"] = rust_spellings(owner, |of| of["name"] == member);
    }
    Ok(shown)
}

fn search(query: &str, kind: Option<&str>, offset: usize, limit: usize) -> Result<Value> {
    let words: Vec<String> = query
        .split(|c: char| c.is_whitespace() || matches!(c, '.' | ':'))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let Some(last) = words.last() else {
        bail!("query cannot be empty");
    };
    let rank = |owner: &str, name: &str, summary: &str| -> Option<u8> {
        let (owner, name) = (owner.to_lowercase(), name.to_lowercase());
        let named = |word: &String| name.contains(word.as_str());
        if words
            .iter()
            .all(|word| named(word) || owner.contains(word.as_str()))
        {
            if !words.iter().any(named) {
                return None;
            }
            return Some(match name.as_str() {
                name if name == last => 0,
                name if name.starts_with(last.as_str()) => 1,
                _ => 2,
            });
        }
        let summary = summary.to_lowercase();
        words
            .iter()
            .all(|word| {
                named(word) || owner.contains(word.as_str()) || summary.contains(word.as_str())
            })
            .then_some(3)
    };
    struct Hit {
        rank: u8,
        kind: &'static str,
        owners: Vec<&'static str>,
        found: String,
    }
    let mut hits: Vec<Hit> = Vec::new();
    let mut said_before: HashMap<(&str, String), usize> = HashMap::new();
    for kind in KINDS
        .into_iter()
        .filter(|each| kind.is_none_or(|kind| kind == *each))
    {
        for entry in entries(kind)? {
            let name = entry["name"].as_str().unwrap_or_default();
            if let Some(rank) = rank("", name, "") {
                hits.push(Hit {
                    rank,
                    kind,
                    owners: Vec::new(),
                    found: name.to_owned(),
                });
            }
            let common = common_members(kind, name);
            for member in listed(entry) {
                let own = member["name"].as_str().unwrap_or_default();
                let summary = member["summary"].as_str().unwrap_or_default();
                let Some(rank) = rank(name, own, summary) else {
                    continue;
                };
                let found = if member["kind"].is_string() {
                    signature(member)
                } else {
                    own.to_owned()
                };
                if common.contains(&found) {
                    continue;
                }
                match said_before.entry((kind, found.clone())) {
                    std::collections::hash_map::Entry::Occupied(at) => {
                        let hit = &mut hits[*at.get()];
                        hit.rank = hit.rank.min(rank);
                        hit.owners.push(name);
                    }
                    std::collections::hash_map::Entry::Vacant(at) => {
                        at.insert(hits.len());
                        hits.push(Hit {
                            rank,
                            kind,
                            owners: vec![name],
                            found,
                        });
                    }
                }
            }
        }
    }
    hits.sort_by_key(|hit| hit.rank);
    let total = hits.len();
    let matches: Vec<Value> = hits
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|hit| {
            let mut shown = json!({ "kind": hit.kind, "found": hit.found });
            if !hit.owners.is_empty() {
                shown["in"] = json!(hit.owners);
            }
            shown
        })
        .collect();
    let next = offset + matches.len();
    Ok(json!({
        "matches": matches,
        "total": total,
        "nextOffset": (next < total).then_some(next),
    }))
}

fn placement(class: &str) -> Map<String, Value> {
    use asterune_game_core::api::{ChildRule, ParentRule};
    let mut map = Map::new();
    map.insert("family".into(), json!(api::family(class).id()));
    map.insert(
        "parents".into(),
        match api::parent_rule(class) {
            ParentRule::Any => json!({"rule": "Any"}),
            ParentRule::Anywhere => json!({"rule": "Anywhere"}),
            ParentRule::Under(classes) => json!({"rule": "Under", "classes": classes}),
            ParentRule::Unparentable => json!({"rule": "Unparentable"}),
        },
    );
    map.insert(
        "children".into(),
        match api::child_rule(class) {
            ChildRule::Any => json!({"rule": "Any"}),
            ChildRule::Storage => json!({"rule": "Storage"}),
            ChildRule::Only(classes) => json!({"rule": "Only", "classes": classes}),
            ChildRule::Nothing => json!({"rule": "Nothing"}),
        },
    );
    map.insert("requiredHome".into(), json!(api::required_home(class)));
    map.insert("naturalHome".into(), json!(api::natural_home(class)));
    map
}

fn rust_spellings(name: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    fn snake(view: &str) -> String {
        let mut out = String::new();
        for (index, c) in view.chars().enumerate() {
            if c.is_uppercase() {
                if index > 0 {
                    out.push('_');
                }
                out.extend(c.to_lowercase());
            } else {
                out.push(c);
            }
        }
        out
    }
    let mut chain = Vec::new();
    let mut at = Some(name.to_owned());
    while let Some(class) = at {
        at = asterune_game_core::api::superclass_of(&class).map(str::to_owned);
        chain.push(class);
    }
    let named: Vec<&str> = entries("classes")
        .into_iter()
        .flatten()
        .filter(|entry| entry["name"] == name)
        .flat_map(|entry| entry["members"].as_array().into_iter().flatten())
        .filter(|member| wanted(member))
        .filter_map(|member| member["name"].as_str())
        .collect();
    let mut members = Map::new();
    let mut views = std::collections::BTreeSet::new();
    for family in asterune_game_core::world_api::FAMILIES {
        if !chain.iter().any(|class| class == family.class) {
            continue;
        }
        for member in family.members {
            if !named.contains(&member.astra) {
                continue;
            }
            members
                .entry(member.astra.to_owned())
                .or_insert_with(|| json!(member.rust));
            if let Some((view, _)) = member.rust.split_once("::") {
                views.insert(view.to_owned());
            }
        }
    }
    let reach: Vec<String> = views
        .iter()
        .map(|view| match view.strip_suffix("Mut") {
            Some(base) => format!("{view}: scene.{}_mut(handle)?", snake(base)),
            None => match view.strip_suffix("Ref") {
                Some(base) => format!("{view}: scene.read().{}(handle)?", snake(base)),
                None => view.clone(),
            },
        })
        .collect();
    json!({ "members": members, "views": reach })
}
