use std::path::Path;

use anyhow::Result;
use asterune_bake::{Bake, Job, MaterialMap};
use asterune_core_types::assets::{self, AssetKind};
use asterune_game_core::instance::object::ComponentKind;
use asterune_game_core::instance::{InstanceArena, paths};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BakedMaterial {
    pub place: String,
    pub target: String,
    pub maps: Vec<(String, String)>,
}

pub fn project_bakes(root: &Path) -> Vec<BakedMaterial> {
    let mut found: Vec<_> = assets::scan(root)
        .assets
        .into_iter()
        .map(|asset| asset.path)
        .filter(|path| path.kind() == AssetKind::Bake)
        .collect();
    found.sort();
    found
        .into_iter()
        .filter_map(|path| {
            let bake = Bake::parse(&asterune_platform::fs::read(path.join(root)).ok()?).ok()?;
            let Job::Material { target, .. } = bake.job else {
                return None;
            };
            let maps: Vec<(String, String)> = bake
                .outputs
                .iter()
                .filter_map(|output| {
                    let map = MaterialMap::from_name(&output.map)?;
                    Some((map.surface_map().to_owned(), output.file.clone()))
                })
                .collect();
            (!maps.is_empty()).then_some(BakedMaterial {
                place: bake.place,
                target,
                maps,
            })
        })
        .collect()
}

pub fn apply(
    game_file: &str,
    game_bytes: &[u8],
    baked: &[BakedMaterial],
) -> Result<(Vec<u8>, usize)> {
    if baked.is_empty() {
        return Ok((game_bytes.to_vec(), 0));
    }
    let places = super::shipped_scenes(game_file, game_bytes)?;
    let mut worn = 0;
    let bytes = super::protect::transform(game_file, game_bytes, places, |arena, place| {
        worn += wear(arena, place, baked);
    })?;
    Ok((bytes, worn))
}

fn wear(arena: &mut InstanceArena, place: &str, baked: &[BakedMaterial]) -> usize {
    let Some(root) = arena
        .iter()
        .find(|node| node.parent.is_none())
        .map(|node| node.id)
    else {
        return 0;
    };
    let mut worn = 0;
    for bake in baked
        .iter()
        .filter(|bake| place.is_empty() || bake.place.is_empty() || bake.place == place)
    {
        let Some(id) = paths::resolve_path(arena, root, &bake.target) else {
            continue;
        };
        if arena
            .object(id)
            .is_none_or(|object| object.renderable.is_none())
        {
            continue;
        }
        arena.edit_builtin(id, ComponentKind::Renderable, |object| {
            if let Some(look) = object.renderable.as_mut() {
                look.wear_baked(&bake.maps);
            }
        });
        worn += 1;
    }
    worn
}

#[cfg(test)]
mod tests {
    use asterune_game_core::World;
    use asterune_game_core::world_api::Object;

    use super::*;

    fn quarry() -> InstanceArena {
        let mut world = World::new();
        let rock = world.spawn(Object::block());
        world.instances_mut().get_mut(rock).unwrap().name = "Rock".into();
        world.instances().share()
    }

    fn bake(place: &str) -> BakedMaterial {
        BakedMaterial {
            place: place.to_owned(),
            target: "World/Rock".to_owned(),
            maps: vec![(
                "ColorMap".to_owned(),
                format!("asset://Images/Bakes/{place}.png"),
            )],
        }
    }

    #[test]
    fn bake_applies_only_to_source_scene() {
        let baked = [bake("caves")];
        assert_eq!(wear(&mut quarry(), "caves", &baked), 1);
        assert_eq!(
            wear(&mut quarry(), "quarry", &baked),
            0,
            "another place's World/Rock"
        );
        assert_eq!(wear(&mut quarry(), "", &baked), 1, "a game of one place");
        assert_eq!(
            wear(&mut quarry(), "quarry", &[bake("")]),
            1,
            "a bake of no place"
        );
    }
}
