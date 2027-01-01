use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::collision::PrimitiveCollider;
use crate::world::model::World;

pub const MAX_COLLISION_GROUPS: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CollisionGroupError {
    Full,
    Unknown,
}

impl CollisionGroupError {
    pub fn reason(self, name: &str) -> String {
        match self {
            Self::Full => format!(
                "cannot register collision group '{name}': all {MAX_COLLISION_GROUPS} groups are in use"
            ),
            Self::Unknown => format!("'{name}' is not a registered collision group"),
        }
    }
}

pub struct CollisionGroups {
    names: Vec<String>,
    apart: [u32; MAX_COLLISION_GROUPS],
    adopted: Vec<String>,
    revision: u64,
}

impl Default for CollisionGroups {
    fn default() -> Self {
        Self {
            names: vec!["Default".to_owned()],
            apart: [0; MAX_COLLISION_GROUPS],
            adopted: Vec::new(),
            revision: 0,
        }
    }
}

impl CollisionGroups {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn table(&self) -> (Vec<String>, Vec<[String; 2]>) {
        let names: Vec<String> = self.names.iter().skip(1).cloned().collect();
        let mut apart = Vec::new();
        for (i, a) in self.names.iter().enumerate() {
            for b in &self.names[i..] {
                if !self.are_collidable(a, b) {
                    apart.push([a.clone(), b.clone()]);
                }
            }
        }
        (names, apart)
    }

    fn adopt(&mut self, names: &[String], apart: &[[String; 2]], keep_own: bool) {
        let (mut own, mut own_apart) = if keep_own {
            self.table()
        } else {
            Default::default()
        };
        own.retain(|name| !self.adopted.contains(name) && !names.contains(name));
        own_apart.retain(|pair| pair.iter().any(|name| own.contains(name)));
        self.names.truncate(1);
        self.apart = [0; MAX_COLLISION_GROUPS];
        for name in names.iter().chain(&own) {
            if let Err(error) = self.create_group(name.clone()) {
                tracing::warn!("{}", error.reason(name));
            }
        }
        for [a, b] in apart.iter().chain(&own_apart) {
            if self.has_group(a) && self.has_group(b) {
                self.set_apart(a, b, true);
            }
        }
        self.adopted = names.to_vec();
        self.revision += 1;
    }

    pub fn create_group(&mut self, name: String) -> Result<(), CollisionGroupError> {
        if self.names.contains(&name) {
            return Ok(());
        }
        if self.names.len() >= MAX_COLLISION_GROUPS {
            return Err(CollisionGroupError::Full);
        }
        self.names.push(name);
        self.revision += 1;
        Ok(())
    }

    pub fn has_group(&self, name: &str) -> bool {
        self.names.iter().any(|candidate| candidate == name)
    }

    pub fn group_names(&self) -> &[String] {
        &self.names
    }

    pub fn remove_group(&mut self, name: &str) -> bool {
        if name == "Default" {
            return false;
        }
        let Some(index) = self.names.iter().position(|candidate| candidate == name) else {
            return false;
        };
        self.names.remove(index);
        self.apart.copy_within(index + 1.., index);
        self.apart[MAX_COLLISION_GROUPS - 1] = 0;
        let below = (1u32 << index) - 1;
        for row in &mut self.apart {
            *row = (*row & below) | ((*row >> 1) & !below);
        }
        self.revision += 1;
        true
    }

    fn set_apart(&mut self, a: &str, b: &str, apart: bool) {
        let (a, b) = (usize::from(self.index_of(a)), usize::from(self.index_of(b)));
        if apart {
            self.apart[a] |= 1 << b;
            self.apart[b] |= 1 << a;
        } else {
            self.apart[a] &= !(1 << b);
            self.apart[b] &= !(1 << a);
        }
    }

    pub fn set_collidable(
        &mut self,
        a: String,
        b: String,
        collidable: bool,
    ) -> Result<(), CollisionGroupError> {
        if !self.has_group(&a) || !self.has_group(&b) {
            return Err(CollisionGroupError::Unknown);
        }
        self.set_apart(&a, &b, !collidable);
        self.revision += 1;
        Ok(())
    }

    pub fn are_collidable(&self, a: &str, b: &str) -> bool {
        let (a, b) = (self.index_of(a), self.index_of(b));
        self.apart[usize::from(a)] & (1 << b) == 0
    }

    pub(crate) fn all_collide(&self) -> bool {
        self.apart.iter().all(|row| *row == 0)
    }

    pub(crate) fn index_of(&self, group: &str) -> u8 {
        self.names.iter().position(|n| n == group).unwrap_or(0) as u8
    }

    pub(crate) fn indices_collide(&self, a: u8, b: u8) -> bool {
        match (self.names.get(a as usize), self.names.get(b as usize)) {
            (Some(a), Some(b)) => self.are_collidable(a, b),
            _ => true,
        }
    }

    #[doc(hidden)]
    pub fn interaction_masks(&self, group: &str) -> (u32, u32) {
        let index = self.names.iter().position(|n| n == group).unwrap_or(0);
        let name = &self.names[index];
        let membership = 1u32 << index;
        let mut filter = 0u32;
        for (other, other_name) in self.names.iter().enumerate() {
            if self.are_collidable(name, other_name) {
                filter |= 1u32 << other;
            }
        }
        (membership, filter)
    }
}

impl World {
    pub fn sync_collision_groups(&mut self) {
        let Some(id) = self.data_model.get_service(ClassId::Physics) else {
            return;
        };
        // Read first: a world sharing its document must not write to it
        // when nothing changed.
        let stamp = match self.node(id).map(|node| &node.component) {
            Some(InstanceComponent::PhysicsSettings(settings)) => settings.groups_stamp,
            _ => return,
        };
        if stamp != self.groups_stamp {
            if let Some(InstanceComponent::PhysicsSettings(settings)) = self
                .data_model
                .instances
                .get(id)
                .map(|node| &node.component)
            {
                self.collision_groups.adopt(
                    &settings.collision_groups,
                    &settings.apart,
                    self.networked,
                );
            }
            self.groups_stamp = stamp;
            self.groups_revision = self.collision_groups.revision();
        } else if self.collision_groups.revision() != self.groups_revision && !self.networked {
            let (names, apart) = self.collision_groups.table();
            if let Some(node) = self.node_mut(id)
                && let InstanceComponent::PhysicsSettings(settings) = &mut node.component
            {
                settings.collision_groups = names;
                settings.apart = apart;
                settings.groups_stamp += 1;
                self.groups_stamp = settings.groups_stamp;
            }
            self.groups_revision = self.collision_groups.revision();
        }
    }

    pub fn set_collision_group(&mut self, id: InstanceId, name: &str) -> bool {
        let group = (!name.is_empty() && name != "Default").then(|| std::sync::Arc::from(name));
        self.edit_builtin(
            id,
            crate::instance::object::ComponentKind::Collider,
            "Collider.CollisionGroup",
            |object| {
                if let Some(collider) = object.collider.as_mut() {
                    collider.collision_group = group;
                }
            },
        )
        .is_ok()
    }

    pub fn collision_groups(&self) -> &CollisionGroups {
        &self.collision_groups
    }

    pub fn collision_groups_mut(&mut self) -> &mut CollisionGroups {
        &mut self.collision_groups
    }

    pub(crate) fn character_collides_with(&self, group: u8, collider: &PrimitiveCollider) -> bool {
        let other = collider
            .object
            .and_then(|id| self.object(id)?.collider.as_ref())
            .map_or(0, |part| {
                self.collision_groups.index_of(part.collision_group_name())
            });
        self.collision_groups.indices_collide(group, other)
    }

    pub fn collision_group_of(&self, id: InstanceId) -> &str {
        self.object(id)
            .and_then(|object| object.collider.as_ref())
            .map_or("Default", |collider| collider.collision_group_name())
    }
}

#[cfg(test)]
mod tests {
    use super::CollisionGroups;

    #[test]
    fn group_removal_remaps_collision_rules() {
        let mut groups = CollisionGroups::default();
        for name in ["Ghosts", "Walls", "Cars", "Players"] {
            groups.create_group(name.into()).unwrap();
        }
        groups
            .set_collidable("Cars".into(), "Players".into(), false)
            .unwrap();
        groups
            .set_collidable("Ghosts".into(), "Ghosts".into(), false)
            .unwrap();
        assert!(!groups.are_collidable("Players", "Cars"));
        assert!(!groups.are_collidable("Ghosts", "Ghosts"));
        assert!(groups.are_collidable("Cars", "Walls"));
        assert!(groups.are_collidable("Nobody", "Cars"));

        assert!(groups.remove_group("Walls"));
        assert!(
            !groups.are_collidable("Cars", "Players"),
            "Cars and Players moved down, still apart"
        );
        assert!(groups.are_collidable("Cars", "Cars"));
        assert!(!groups.are_collidable("Ghosts", "Ghosts"));
        assert!(groups.remove_group("Ghosts"));
        assert!(!groups.are_collidable("Players", "Cars"));
        assert!(groups.are_collidable("Default", "Default"));
        groups
            .set_collidable("Cars".into(), "Players".into(), true)
            .unwrap();
        assert!(groups.all_collide());
    }
}
