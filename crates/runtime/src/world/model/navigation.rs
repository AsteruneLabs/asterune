use std::collections::{HashMap, HashSet};

use glam::Vec3;

use crate::enums;
use crate::instance::{ClassId, ComponentClass, InstanceComponent, InstanceId};
use crate::world::model::World;
use crate::world::navigation::{NavArea, NavLink, NavSnapshot};

impl World {
    pub fn navigation_snapshot(&self, with_materials: bool) -> NavSnapshot {
        let colliders = self.primitive_colliders();
        let instances = self.instances();
        let materials: HashMap<u64, &'static str> = if with_materials {
            let scene = self.physics_scene();
            colliders
                .iter()
                .filter_map(|collider| collider.object)
                .filter_map(|id| Some((id, enums::material_name(scene.collider(id)?.material))))
                .collect()
        } else {
            HashMap::new()
        };
        let areas: Vec<NavArea> = instances
            .builtin_ids(crate::instance::object::ComponentKind::NavArea)
            .iter()
            .filter_map(|&id| {
                let object = self.world_object(id)?;
                let area = object.nav_area()?;
                let pose = self.world_pose(id)?;
                Some(NavArea {
                    part: id,
                    center: pose.position,
                    rotation: pose.rotation,
                    half: object.size() * 0.5,
                    label: area.label.clone(),
                    pass_through: area.pass_through,
                })
            })
            .collect();
        let mut links = Vec::new();
        for &id in instances.component_ids(ComponentClass::Pathfinding).iter() {
            let Some(node) = instances.get(id) else {
                continue;
            };
            let InstanceComponent::Pathfinding(settings) = &node.component else {
                continue;
            };
            if node.class == ClassId::PathfindingLink {
                let end = |end: Option<InstanceId>| -> Option<Vec3> {
                    let end = end?;
                    self.world_object(end)?;
                    Some(self.world_pose(end)?.position)
                };
                if let (Some(from), Some(to)) =
                    (end(settings.attachment0), end(settings.attachment1))
                {
                    links.push(NavLink {
                        from,
                        to,
                        label: settings.label.clone(),
                        bidirectional: settings.bidirectional,
                    });
                }
            }
        }
        NavSnapshot {
            colliders,
            ground: self.ground(),
            materials,
            areas,
            links,
            ignored: self.character_part_ids(),
        }
    }

    fn character_part_ids(&self) -> HashSet<u64> {
        let instances = self.instances();
        let mut ignored = HashSet::new();
        for &id in instances
            .builtin_ids(crate::instance::object::ComponentKind::Movement)
            .iter()
        {
            let Some(root) = self.controller_root(id) else {
                continue;
            };
            ignored.extend(self.parts_under(id));
            ignored.insert(id);
            ignored.insert(root);
        }
        ignored
    }
}
