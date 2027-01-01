use std::sync::Arc;

use anyhow::{Result, anyhow};
use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_game_core::scene::{self, SceneTemplate};

use super::{Document, name_inserted, parent_inserted_error};
use crate::text::{Policy, tr};

pub fn instance_of(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    scene::outermost_instance(arena, id)
}

impl<P: Policy> Document<P> {
    pub fn insert_scene(
        &mut self,
        template: Arc<SceneTemplate>,
        parent: InstanceId,
    ) -> Result<InstanceId> {
        if self.arena.get(parent).is_none() {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.labels.prefab_no_longer_exists")
            ));
        }
        let title = scene::root_name(&template.key).to_owned();
        self.edit(format!("Insert {title}"), move |arena| {
            let instance = asterune_game_core::instance::fresh_unique_id();
            let made = scene::instantiate(arena, &template, parent, instance)
                .map_err(parent_inserted_error::<P>)?;
            name_inserted::<P>(arena, parent, made, &title)?;
            Ok(made)
        })
    }

    pub fn open_beside(&mut self, template: Arc<SceneTemplate>, title: &str) -> Result<InstanceId> {
        let parent = self.scene_root().ok_or_else(|| {
            anyhow!("Cannot load another scene because the current scene has no root")
        })?;
        let title = title.to_owned();
        self.edit(
            format!("Load {title} alongside current scene"),
            move |arena| {
                let instance = asterune_game_core::instance::fresh_unique_id();
                let made = scene::instantiate(arena, &template, parent, instance)
                    .map_err(parent_inserted_error::<P>)?;
                name_inserted::<P>(arena, parent, made, &title)?;
                if let Some(link) = arena.get_mut(made).and_then(|node| node.scene.as_mut()) {
                    link.beside = true;
                }
                Ok(made)
            },
        )
    }

    pub fn beside(&self) -> Vec<(InstanceId, String)> {
        let Some(root) = self.scene_root() else {
            return Vec::new();
        };
        self.arena
            .child_ids(root)
            .iter()
            .filter_map(|&id| {
                let link = self.arena.get(id)?.scene.as_deref()?;
                link.beside.then(|| (id, link.source.clone()))
            })
            .collect()
    }

    pub fn close_beside(&mut self, id: InstanceId) -> Result<()> {
        if !self.beside().iter().any(|(beside, _)| *beside == id) {
            return Err(anyhow!(
                "This scene is not loaded alongside the current scene"
            ));
        }
        self.edit("Unload scene", move |arena| {
            arena.destroy(id).map_err(|error| anyhow!("{error:?}"))?;
            Ok(())
        })
    }

    pub fn unlink(&mut self, ids: impl IntoIterator<Item = InstanceId>) -> Result<usize> {
        let instances: Vec<InstanceId> = ids
            .into_iter()
            .filter(|id| self.arena.get(*id).is_some_and(|node| node.scene.is_some()))
            .collect();
        if instances.is_empty() {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.messages.no_prefab_instance_selection")
            ));
        }
        let count = instances.len();
        self.edit(
            if count == 1 {
                "Unlink"
            } else {
                "Unlink Instances"
            },
            move |arena| {
                for instance in instances {
                    scene::unlink(arena, instance);
                }
                Ok(count)
            },
        )
    }

    pub fn adopt_as_instance(
        &mut self,
        root: InstanceId,
        key: &str,
        source_ids: std::collections::HashMap<u64, u64>,
    ) -> Result<()> {
        let Some(instance) = self.arena.unique_id(root) else {
            return Err(anyhow!("instance has no unique ID"));
        };
        let key = key.to_owned();
        self.edit(
            format!("Make Prefab {}", scene::root_name(&key)),
            move |arena| {
                for id in arena.descendants(root) {
                    let Some(old) = arena.unique_id(id) else {
                        continue;
                    };
                    if let Some(source) = source_ids.get(&old) {
                        let _ = arena.set_unique_id(id, Some(scene::derive_id(instance, *source)));
                    }
                }
                if let Some(node) = arena.get_mut(root) {
                    node.scene = Some(Box::new(scene::SceneLink::new(key)));
                }
                Ok(())
            },
        )
    }

    pub fn ensure_unique_ids(&mut self, root: InstanceId) {
        let mut ids = vec![root];
        ids.extend(self.arena.descendants(root));
        for id in ids {
            self.arena.ensure_unique_id(id);
        }
    }
}
