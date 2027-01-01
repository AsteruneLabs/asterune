use crate::datamodel::RuntimeContext;
use crate::instance::{ClassId, InstanceArena, InstanceBuilder, InstanceComponent};
use crate::world::World;

mod lighting;

pub(crate) use lighting::tree_world_for;
pub use lighting::{
    NEW_PLACE_BRIGHTNESS, new_place_arena, new_place_environment, new_place_lighting,
};

pub fn scripts(world: &World) -> Vec<(String, ClassId, String)> {
    world
        .instances()
        .iter()
        .filter_map(|node| {
            let InstanceComponent::Script(script) = &node.component else {
                return None;
            };
            Some((
                world
                    .instances()
                    .full_name(node.id)
                    .unwrap_or_else(|| node.name.clone()),
                node.class,
                script.source.clone(),
            ))
        })
        .collect()
}

#[allow(unused_imports)]
use {InstanceArena as _, InstanceBuilder as _, RuntimeContext as _};
