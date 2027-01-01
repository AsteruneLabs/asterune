use std::collections::{BTreeMap, HashSet};
use std::fmt;

use crate::enums::material_name;
use crate::instance::object::ComponentKind;
use crate::instance::{ClassId, ComponentClass, InstanceComponent, InstanceId, TerrainMaterial};
use crate::world::World;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingVariant {
    pub name: String,
    pub worn_by: InstanceId,
    path: String,
    material: Option<String>,
    others: usize,
}

impl fmt::Display for MissingVariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path)?;
        if self.others > 0 {
            write!(f, " (and {} more)", self.others)?;
        }
        write!(
            f,
            ": there is no MaterialVariant {:?} in Materials, so ",
            self.name
        )?;
        match &self.material {
            Some(material) => write!(f, "it shows plain {material}"),
            None => write!(f, "only its own Surface shows"),
        }
    }
}

pub fn missing_material_variants(world: &World) -> Vec<MissingVariant> {
    let arena = world.instances();
    let service = world.data_model.get_service(ClassId::Materials);
    let known: HashSet<&str> = arena
        .component_ids(ComponentClass::VisualEffect)
        .iter()
        .filter_map(|id| arena.get(*id))
        .filter(|node| matches!(node.component, InstanceComponent::MaterialVariant(_)))
        .filter(|node| service.is_some_and(|service| arena.is_descendant_of(node.id, service)))
        .map(|node| node.name.as_str())
        .collect();
    let mut missing: BTreeMap<&str, MissingVariant> = BTreeMap::new();
    let mut wear = |name, worn_by, material| {
        if known.contains(name) {
            return;
        }
        if let Some(missing) = missing.get_mut(name) {
            missing.others += 1;
            return;
        }
        missing.insert(
            name,
            MissingVariant {
                name: name.to_owned(),
                worn_by,
                path: arena.full_name(worn_by).unwrap_or_default(),
                material,
                others: 0,
            },
        );
    };
    for id in arena.builtin_ids(ComponentKind::Renderable).iter() {
        let look = arena
            .object(*id)
            .and_then(|object| object.renderable.as_ref());
        if let Some(look) = look
            && !look.material_variant().is_empty()
        {
            let plain = look
                .surface
                .is_none()
                .then(|| material_name(look.material).to_owned());
            wear(look.material_variant(), *id, plain);
        }
    }
    if let Some((id, terrain)) = world.terrain_id().zip(world.terrain()) {
        let palette = terrain.field.palette();
        for (index, entry) in &palette.entries {
            if let (Some(name), Some(material)) =
                (&entry.variant, TerrainMaterial::from_index(*index))
            {
                let plain = material_name(palette.wire(material)).to_owned();
                wear(name, id, Some(plain));
            }
        }
    }
    missing.into_values().collect()
}
