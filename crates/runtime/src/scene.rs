pub mod expand;
pub mod flat;
pub mod live;
pub mod template;
pub mod write;

use serde::{Deserialize, Serialize};

pub use template::SceneTemplate;

pub const SCENES_DIRECTORY: &str = "scenes";
pub const SCENE_FILE: &str = "scene.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneLink {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unresolved: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale: Option<String>,
    #[serde(skip)]
    pub beside: bool,
}

impl SceneLink {
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            unresolved: None,
            stale: None,
            beside: false,
        }
    }

    pub fn is_broken(&self) -> bool {
        self.unresolved.is_some()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneAbout {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub meta: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<Vec<String>>,
}

pub fn root_name(key: &str) -> &str {
    let inner = split_package_key(key).map_or(key, |(_, inner)| inner);
    inner.rsplit('/').next().unwrap_or(inner)
}

pub fn package_key(package: impl std::fmt::Display, key: &str) -> String {
    format!("{package}:{key}")
}

pub fn split_package_key(key: &str) -> Option<(&str, &str)> {
    if !key.starts_with('@') {
        return None;
    }
    key.split_once(':')
}

pub fn is_scene_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 512
        && !key.contains('\\')
        && key
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
}

const fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

const fn inverse(c: u64) -> u64 {
    let mut x = c;
    let mut step = 0;
    while step < 6 {
        x = x.wrapping_mul(2u64.wrapping_sub(c.wrapping_mul(x)));
        step += 1;
    }
    x
}

const fn unshift(y: u64, k: u32) -> u64 {
    let mut x = y;
    let mut shift = k;
    while shift < 64 {
        x ^= y >> shift;
        shift += k;
    }
    x
}

const fn unmix(mut z: u64) -> u64 {
    z = unshift(z, 31).wrapping_mul(inverse(0x94d0_49bb_1331_11eb));
    z = unshift(z, 27).wrapping_mul(inverse(0xbf58_476d_1ce4_e5b9));
    unshift(z, 30)
}

pub const fn derive_id(instance: u64, source: u64) -> u64 {
    mix(instance ^ mix(source))
}

pub const fn source_id(instance: u64, derived: u64) -> u64 {
    unmix(unmix(derived) ^ instance)
}

#[cfg(test)]
mod tests;

pub fn instance_of(
    arena: &crate::instance::InstanceArena,
    id: crate::instance::InstanceId,
) -> Option<crate::instance::InstanceId> {
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        let node = arena.get(current)?;
        if node.scene.is_some() {
            return Some(current);
        }
        cursor = node.parent;
    }
    None
}

pub fn enclosing_instance(
    arena: &crate::instance::InstanceArena,
    id: crate::instance::InstanceId,
) -> Option<crate::instance::InstanceId> {
    arena
        .get(id)?
        .parent
        .and_then(|parent| instance_of(arena, parent))
}

pub fn outermost_instance(
    arena: &crate::instance::InstanceArena,
    id: crate::instance::InstanceId,
) -> Option<crate::instance::InstanceId> {
    let mut found = instance_of(arena, id)?;
    while let Some(outer) = enclosing_instance(arena, found) {
        found = outer;
    }
    Some(found)
}

pub fn instances(arena: &crate::instance::InstanceArena) -> Vec<crate::instance::InstanceId> {
    arena
        .ids_where(|node| node.scene.is_some())
        .into_iter()
        .filter(|id| enclosing_instance(arena, *id).is_none())
        .collect()
}

pub fn instantiate(
    arena: &mut crate::instance::InstanceArena,
    template: &SceneTemplate,
    parent: crate::instance::InstanceId,
    instance: u64,
) -> Result<crate::instance::InstanceId, crate::instance::ArenaError> {
    let ids = |from: crate::instance::InstanceId| {
        if from == template.root {
            instance
        } else {
            derive_id(instance, template.arena.unique_id(from).unwrap_or_default())
        }
    };
    let root = arena.graft_with_ids(&template.arena, template.root, parent, &ids)?;
    if let Some(node) = arena.get_mut(root) {
        node.scene = Some(Box::new(SceneLink::new(template.key.clone())));
    }
    Ok(root)
}

pub fn unlink(
    arena: &mut crate::instance::InstanceArena,
    root: crate::instance::InstanceId,
) -> bool {
    let Some(node) = arena.get_mut(root) else {
        return false;
    };
    if node.scene.take().is_none() {
        return false;
    }
    let Some(outer) = arena.unique_id(root) else {
        return true;
    };
    let inner: Vec<crate::instance::InstanceId> = arena
        .descendants(root)
        .into_iter()
        .filter(|id| arena.get(*id).is_some_and(|node| node.scene.is_some()))
        .filter(|id| enclosing_instance(arena, *id).is_none())
        .collect();
    for held in inner {
        let Some(held_uid) = arena.unique_id(held) else {
            continue;
        };
        let held_source = source_id(outer, held_uid);
        for id in arena.descendants(held) {
            let Some(uid) = arena.unique_id(id) else {
                continue;
            };
            let in_outer = source_id(outer, uid);
            let own = source_id(held_source, in_outer);
            let _ = arena.set_unique_id(id, Some(derive_id(held_uid, own)));
        }
    }
    true
}
