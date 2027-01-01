use std::collections::{HashMap, HashSet};

use asterune_game_core::Payload;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId, InstanceNode};
use asterune_game_core::reflection::{self, Variant};
use serde_json::{Value, json};

use super::StudioHost;
use crate::i18n::tr;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct User {
    pub(crate) holder: InstanceId,
    pub(crate) via: String,
}

fn points(arena: &InstanceArena, node: &InstanceNode, known: &mut HashMap<ClassId, bool>) -> bool {
    *known.entry(node.class).or_insert_with(|| {
        reflection::reference_slots(arena, node.id)
            .iter()
            .any(|slot| matches!(slot.value, Variant::Instance(_)))
    })
}

pub(crate) fn users_of(arena: &InstanceArena, targets: &[InstanceId]) -> Vec<(InstanceId, User)> {
    let targets_set: HashSet<InstanceId> = targets.iter().copied().collect();
    let mut known = HashMap::new();
    let mut found = Vec::new();
    for node in arena.iter() {
        if targets_set.contains(&node.id) {
            continue;
        }
        if points(arena, node, &mut known) {
            for slot in reflection::reference_slots(arena, node.id) {
                if let Variant::Instance(Some(target)) = slot.value
                    && targets_set.contains(&target)
                {
                    found.push((
                        target,
                        User {
                            holder: node.id,
                            via: slot.label.to_owned(),
                        },
                    ));
                }
            }
        }
        for (name, value) in node.attributes.iter() {
            if let Variant::Instance(Some(target)) = value
                && targets_set.contains(target)
            {
                found.push((
                    *target,
                    User {
                        holder: node.id,
                        via: format!("@{name}"),
                    },
                ));
            }
        }
    }
    for &target in targets {
        for (holder, via) in arena.component_referrers(target) {
            if !targets_set.contains(&holder) {
                found.push((target, User { holder, via }));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

pub(crate) struct UsersIndex {
    key: (u64, u64, usize),
    users: HashMap<InstanceId, Vec<User>>,
}

impl UsersIndex {
    fn of(arena: &InstanceArena, key: (u64, u64, usize)) -> Self {
        let mut known = HashMap::new();
        let mut users: HashMap<InstanceId, Vec<User>> = HashMap::new();
        for node in arena.iter() {
            if points(arena, node, &mut known) {
                for slot in reflection::reference_slots(arena, node.id) {
                    if let Variant::Instance(Some(target)) = slot.value
                        && target != node.id
                    {
                        users.entry(target).or_default().push(User {
                            holder: node.id,
                            via: slot.label.to_owned(),
                        });
                    }
                }
            }
            for (name, value) in node.attributes.iter() {
                if let Variant::Instance(Some(target)) = value
                    && *target != node.id
                {
                    users.entry(*target).or_default().push(User {
                        holder: node.id,
                        via: format!("@{name}"),
                    });
                }
            }
        }
        Self { key, users }
    }
}

impl StudioHost {
    pub(super) fn users_of_one(
        &self,
        document: &crate::StudioDocument,
        id: InstanceId,
    ) -> Vec<User> {
        let arena = document.arena();
        let key = super::document_key(document);
        let mut index = self.users_index.borrow_mut();
        if !index.as_ref().is_some_and(|index| index.key == key) {
            *index = Some(UsersIndex::of(arena, key));
        }
        let mut found: Vec<User> = index
            .as_ref()
            .and_then(|index| index.users.get(&id))
            .cloned()
            .unwrap_or_default();
        for (holder, via) in arena.component_referrers(id) {
            if holder != id {
                found.push(User { holder, via });
            }
        }
        found.sort();
        found.dedup();
        found
    }

    pub(super) fn used_by(&self, payload: &Value) -> Result<Value, String> {
        let id = payload
            .uint("id")
            .ok_or_else(|| "document.usedBy expects an id".to_owned())?;
        let project = self.project.borrow();
        let arena = project.document().arena();
        Ok(json!(
            self.users_of_one(project.document(), id)
                .into_iter()
                .filter_map(|user| {
                    let node = arena.get(user.holder)?;
                    Some(json!({
                        "id": user.holder,
                        "name": node.name,
                        "class": node.class.name(),
                        "path": arena.full_name(user.holder).unwrap_or_else(|| node.name.clone()),
                        "via": user.via,
                    }))
                })
                .collect::<Vec<_>>()
        ))
    }

    pub(super) fn warn_deleted_users(&self, users: &[(InstanceId, String)]) {
        if users.is_empty() {
            return;
        }
        let shown: Vec<&str> = users.iter().take(3).map(|(_, via)| via.as_str()).collect();
        self.push(json!({
            "kind": "output",
            "severity": "warning",
            "text": tr!(
                "properties.references.deleted_still_used",
                count = users.len(),
                list = shown.join(", ")
            ),
        }));
    }
}

pub(crate) fn deleted_users(
    arena: &InstanceArena,
    targets: &[InstanceId],
) -> Vec<(InstanceId, String)> {
    let mut gone: Vec<InstanceId> = Vec::new();
    for &target in targets {
        gone.push(target);
        gone.extend(arena.descendants(target));
    }
    let gone_set: HashSet<InstanceId> = gone.iter().copied().collect();
    users_of(arena, &gone)
        .into_iter()
        .filter(|(_, user)| !gone_set.contains(&user.holder))
        .map(|(_, user)| {
            let holder = arena
                .get(user.holder)
                .map_or_else(String::new, |node| node.name.clone());
            let via = if user.via.starts_with('@') {
                format!("{holder}{}", user.via)
            } else {
                format!("{holder}.{}", user.via)
            };
            (user.holder, via)
        })
        .collect()
}
