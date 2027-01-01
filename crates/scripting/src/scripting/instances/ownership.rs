use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::instance::ClassId;

const API: &str = include_str!("../../../../game-core/astra-api.json");

#[derive(serde::Deserialize)]
struct Dump {
    classes: Vec<DumpClass>,
}

#[derive(serde::Deserialize)]
struct DumpClass {
    name: String,
    members: Vec<DumpMember>,
}

#[derive(serde::Deserialize)]
struct DumpMember {
    name: String,
}

fn declared() -> Option<&'static HashMap<String, Vec<String>>> {
    static DECLARED: OnceLock<Option<HashMap<String, Vec<String>>>> = OnceLock::new();
    DECLARED
        .get_or_init(|| {
            let dump: Dump = serde_json::from_str(API).ok()?;
            let mut declared: HashMap<String, Vec<String>> = HashMap::new();
            for class in dump.classes {
                for member in class.members {
                    declared
                        .entry(member.name)
                        .or_default()
                        .push(class.name.clone());
                }
            }
            Some(declared)
        })
        .as_ref()
}

pub(crate) type Owners = Option<Arc<[bool]>>;

pub(crate) fn owners(name: &str) -> Owners {
    static CACHE: OnceLock<Mutex<HashMap<String, Owners>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some(owners) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(name) {
        return owners.clone();
    }
    let owners = compute(name);
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(name.to_owned(), owners.clone());
    owners
}

fn compute(name: &str) -> Owners {
    let classes = declared()?.get(name)?;
    if classes.iter().any(|class| class == "Instance") {
        return None;
    }
    let size = ClassId::ALL
        .iter()
        .map(|class| *class as usize + 1)
        .max()
        .unwrap_or(0);
    let mut table = vec![false; size];
    for class in ClassId::ALL {
        table[*class as usize] = crate::api::ancestry(class.name())
            .any(|ancestor| classes.iter().any(|declared| declared == ancestor));
    }
    Some(table.into())
}

pub(crate) fn owns(owners: &Owners, class: Option<ClassId>) -> bool {
    match (owners, class) {
        (Some(table), Some(class)) => table.get(class as usize).copied().unwrap_or(true),
        _ => true,
    }
}
