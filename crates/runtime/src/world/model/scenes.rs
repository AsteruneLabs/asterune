use asterune_platform::time::Instant;
use std::collections::BTreeSet;
use std::sync::Arc;

use glam::{Quat, Vec3};

use crate::instance::{ClassId, InstanceId};
use crate::scene::SceneTemplate;
use crate::scene::live::{
    LoadOptions, LoadedScene, SceneEvent, SceneEventKind, SceneHandle, SceneSource, SceneState,
};
use crate::world::model::{EventLog, World};

impl World {
    pub fn set_scene_source(&mut self, source: Arc<dyn SceneSource>) {
        self.scenes.keys = source.keys().into_iter().collect();
        self.scenes.source = Some(source);
    }

    pub fn scene_keys(&self) -> impl Iterator<Item = &str> {
        self.scenes.keys.iter().map(String::as_str)
    }

    pub fn scene_descriptor(&self, key: &str) -> Option<crate::session::PlaceDescriptor> {
        if let Some(info) = self.places.find(key) {
            return Some(info.clone());
        }
        self.scenes.knows(key).then(|| {
            let mut info = crate::session::PlaceDescriptor::lone(crate::scene::root_name(key), 0);
            info.key = key.to_owned();
            info
        })
    }

    pub fn loaded_scenes(&self) -> &[LoadedScene] {
        &self.scenes.loaded
    }

    pub fn loaded_scene(&self, handle: SceneHandle) -> Option<&LoadedScene> {
        self.scenes.find(handle)
    }

    pub fn main_scene(&self) -> Option<&LoadedScene> {
        self.scenes
            .loaded
            .iter()
            .find(|scene| scene.main && scene.state == SceneState::Loaded)
    }

    pub fn scene_events(&self) -> &EventLog<SceneEvent> {
        &self.scenes.events
    }

    pub(crate) fn begin_frame_scenes(&mut self) {
        self.scenes.events.begin_frame();
    }

    pub fn note_main_scene(&mut self, key: &str, root: InstanceId) -> SceneHandle {
        let handle = self.scenes.handle();
        self.scenes.loaded.push(LoadedScene {
            handle,
            key: key.to_owned(),
            main: true,
            state: SceneState::Loaded,
            root: Some(root),
            options: LoadOptions::default(),
            error: None,
            load_seconds: Some(0.0),
            requested: Instant::now(),
            leaving: None,
            streaming: None,
        });
        handle
    }

    pub fn adopt_main_scene(&mut self, key: &str) -> Option<SceneHandle> {
        let root = crate::game::scene_root_in(self.instances(), key)?;
        let world = self.world_root_id();
        let held = match crate::scene::flat::flatten(self.instances_mut(), world, root) {
            Some(_) => world,
            None => root,
        };
        Some(self.note_main_scene(key, held))
    }

    pub fn resume_main_scene(&mut self, key: &str) -> Option<SceneHandle> {
        let flat = self.scenes.template_now(key).is_ok_and(|template| {
            template
                .arena
                .get(template.root)
                .is_some_and(crate::scene::flat::stands_in)
        });
        let held = if flat {
            self.world_root_id()
        } else {
            crate::game::scene_root_in(self.instances(), key)?
        };
        Some(self.note_main_scene(key, held))
    }

    pub(crate) fn flat_main_content(&self, keep: &[InstanceId]) -> Vec<InstanceId> {
        let world = self.world_root_id();
        let arena = self.instances();
        let mut skip: std::collections::HashSet<InstanceId> = keep.iter().copied().collect();
        skip.extend(
            self.scenes
                .loaded
                .iter()
                .filter_map(|scene| scene.root)
                .filter(|root| *root != world),
        );
        let bodies = self.player_bodies();
        arena
            .children(world)
            .into_iter()
            .filter(|id| {
                !skip.contains(id)
                    && arena
                        .get(*id)
                        .is_some_and(|node| node.archivable && node.class != ClassId::Camera)
                    && !bodies
                        .iter()
                        .any(|(_, body)| *body == *id || arena.is_descendant_of(*body, *id))
            })
            .collect()
    }

    fn ensure_terrain(&mut self) {
        if self.terrain_id().is_some() || asterune_core_types::terrain::algorithms().is_none() {
            return;
        }
        let world = self.world_root_id();
        let terrain = self.instances_mut().allocate(
            ClassId::Terrain,
            "Terrain",
            crate::instance::InstanceComponent::Terrain(Box::default()),
        );
        let _ = self.instances_mut().set_parent(terrain, Some(world));
    }

    fn check_scene(&self, key: &str) -> Result<(), String> {
        if !crate::scene::is_scene_key(key) {
            return Err(format!("'{key}' is not a scene key"));
        }
        if self.scenes.source.is_none() && !self.scenes.knows(key) {
            return Err("this World has no scenes to load from".into());
        }
        if !self.scenes.knows(key) {
            let mut known: Vec<&str> = self.scene_keys().collect();
            known.truncate(12);
            return Err(format!(
                "there is no scene '{key}' (the game has {})",
                if known.is_empty() {
                    "none".to_owned()
                } else {
                    known.join(", ")
                }
            ));
        }
        Ok(())
    }

    pub fn load_scene(&mut self, key: &str, options: LoadOptions) -> Result<SceneHandle, String> {
        self.request_scene(key, options, false)
    }

    pub fn change_scene(&mut self, key: &str, options: LoadOptions) -> Result<SceneHandle, String> {
        self.request_scene(key, options, true)
    }

    fn request_scene(
        &mut self,
        key: &str,
        options: LoadOptions,
        main: bool,
    ) -> Result<SceneHandle, String> {
        self.check_scene(key)?;
        if let Some(parent) = options.parent
            && self.node(parent).is_none()
        {
            return Err("the parent to load into is gone".into());
        }
        if main && (options.parent.is_some() || options.players.is_some()) {
            return Err("a main scene is the whole World's, for everyone".into());
        }
        self.scenes.begin_read(key)?;
        if main {
            let superseded: Vec<SceneHandle> = self
                .scenes
                .loaded
                .iter()
                .filter(|scene| scene.main && scene.state == SceneState::Loading)
                .map(|scene| scene.handle)
                .collect();
            for handle in superseded {
                self.unload_scene(handle);
            }
        }
        let handle = self.scenes.handle();
        self.scenes.loaded.push(LoadedScene {
            handle,
            key: key.to_owned(),
            main,
            state: SceneState::Loading,
            root: None,
            options,
            error: None,
            load_seconds: None,
            requested: Instant::now(),
            leaving: None,
            streaming: None,
        });
        self.scenes.events.push(SceneEvent {
            handle,
            key: key.to_owned(),
            kind: SceneEventKind::Loading,
        });
        if main {
            self.show_loading_screen();
        }
        Ok(handle)
    }

    pub fn preload_scene(&mut self, key: &str) -> Result<(), String> {
        self.check_scene(key)?;
        self.scenes.begin_read(key)
    }

    pub fn scene_ready(&mut self, key: &str) -> bool {
        self.scenes.collect_reads();
        self.scenes.cache.contains_key(key)
    }

    pub fn unload_scene(&mut self, handle: SceneHandle) -> bool {
        self.unload_scene_keeping(handle, &[])
    }

    fn unload_scene_keeping(&mut self, handle: SceneHandle, keep: &[InstanceId]) -> bool {
        let world = self.world_root_id();
        let Some(scene) = self.scenes.find_mut(handle) else {
            return false;
        };
        match scene.state {
            SceneState::Unloading => return true,
            SceneState::Loading | SceneState::Failed => {
                let key = scene.key.clone();
                let cancelled_main = scene.main && scene.state == SceneState::Loading;
                self.scenes.loaded.retain(|scene| scene.handle != handle);
                self.scenes.events.push(SceneEvent {
                    handle,
                    key,
                    kind: SceneEventKind::Unloaded,
                });
                if cancelled_main
                    && !self
                        .scenes
                        .loaded
                        .iter()
                        .any(|scene| scene.main && scene.state == SceneState::Loading)
                {
                    self.hide_loading_screen();
                }
                return true;
            }
            SceneState::Loaded => scene.state = SceneState::Unloading,
        }
        let key = scene.key.clone();
        if scene.root == Some(world) {
            let leaving = self.flat_main_content(keep);
            if let Some(scene) = self.scenes.find_mut(handle) {
                scene.leaving = Some(leaving);
            }
        }
        self.scenes.events.push(SceneEvent {
            handle,
            key,
            kind: SceneEventKind::Unloading,
        });
        true
    }

    pub fn note_asset_stream(&mut self, stream: crate::scene::live::AssetStream) {
        for scene in &mut self.scenes.loaded {
            if let Some(watch) = scene.streaming.as_mut()
                && watch.note(&stream)
            {
                scene.streaming = None;
            }
        }
        self.scenes.stream = Some(stream);
    }

    pub fn scene_of(&self, id: InstanceId) -> Option<SceneHandle> {
        let arena = self.instances();
        let mut best: Option<(SceneHandle, usize)> = None;
        for scene in &self.scenes.loaded {
            let Some(root) = scene.root else { continue };
            if scene.state != SceneState::Loaded && scene.state != SceneState::Unloading {
                continue;
            }
            if id == root || arena.is_descendant_of(id, root) {
                let mut depth = 0;
                let mut at = arena.get(root).and_then(|node| node.parent);
                while let Some(parent) = at {
                    depth += 1;
                    at = arena.get(parent).and_then(|node| node.parent);
                }
                if best.is_none_or(|(_, deepest)| depth > deepest) {
                    best = Some((scene.handle, depth));
                }
            }
        }
        best.map(|(handle, _)| handle)
    }

    fn drop_loaded_scene(&mut self, handle: SceneHandle, key: String, root: Option<InstanceId>) {
        let world = self.world_root_id();
        if root == Some(world) {
            let leaving = self
                .scenes
                .find_mut(handle)
                .and_then(|scene| scene.leaving.take())
                .unwrap_or_else(|| self.flat_main_content(&[]));
            for id in leaving {
                if self.node(id).is_some_and(|node| node.parent == Some(world)) {
                    self.release_pooled_under(id);
                    let _ = self.instances_mut().destroy(id);
                }
            }
            let replaced = self
                .scenes
                .loaded
                .iter()
                .any(|scene| scene.handle != handle && scene.main && scene.root == Some(world));
            if !replaced {
                crate::scene::flat::leave(self.instances_mut(), world);
            }
            self.ensure_terrain();
        } else if let Some(root) = root {
            self.release_pooled_under(root);
            let _ = self.instances_mut().destroy(root);
            self.set_replication_audience(root, None);
        }
        self.scenes.loaded.retain(|scene| scene.handle != handle);
        self.scenes.events.push(SceneEvent {
            handle,
            key,
            kind: SceneEventKind::Unloaded,
        });
        self.drop_scenes_without_roots();
    }

    fn drop_scenes_without_roots(&mut self) {
        let orphans: Vec<(SceneHandle, String)> = self
            .scenes
            .loaded
            .iter()
            .filter(|scene| matches!(scene.state, SceneState::Loaded | SceneState::Unloading))
            .filter(|scene| {
                scene
                    .root
                    .is_none_or(|root| self.instances().get(root).is_none())
            })
            .map(|scene| (scene.handle, scene.key.clone()))
            .collect();
        for (handle, key) in orphans {
            self.drop_loaded_scene(handle, key, None);
        }
    }

    pub fn step_scenes(&mut self) {
        let leaving: Vec<(SceneHandle, String, Option<InstanceId>)> = self
            .scenes
            .loaded
            .iter()
            .filter(|scene| scene.state == SceneState::Unloading)
            .map(|scene| (scene.handle, scene.key.clone(), scene.root))
            .collect();
        for (handle, key, root) in leaving {
            self.drop_loaded_scene(handle, key, root);
        }
        self.drop_scenes_without_roots();
        if let Some((handle, key)) = self.scenes.main_changed.take() {
            self.scenes.events.push(SceneEvent {
                handle,
                key,
                kind: SceneEventKind::MainChanged,
            });
        }

        if !self
            .scenes
            .loaded
            .iter()
            .any(|scene| scene.state == SceneState::Loading)
        {
            self.settle_features();
            return;
        }
        let mut main_failed = false;
        self.scenes.collect_reads();
        for (key, error) in std::mem::take(&mut self.scenes.failed_reads) {
            for scene in self
                .scenes
                .loaded
                .iter_mut()
                .filter(|scene| scene.key == key && scene.state == SceneState::Loading)
            {
                scene.state = SceneState::Failed;
                scene.error = Some(error.clone());
                main_failed |= scene.main;
                self.scenes.events.push(SceneEvent {
                    handle: scene.handle,
                    key: key.clone(),
                    kind: SceneEventKind::Failed(error.clone()),
                });
            }
        }
        let ready: Vec<(SceneHandle, Arc<SceneTemplate>)> = self
            .scenes
            .loaded
            .iter()
            .filter(|scene| scene.state == SceneState::Loading)
            .filter_map(|scene| {
                let template = self.scenes.cache.get(&scene.key)?;
                Some((scene.handle, template.clone()))
            })
            .collect();
        if main_failed {
            self.hide_loading_screen();
        }
        for (handle, template) in ready {
            self.enter_scene(handle, &template);
        }
        self.settle_features();
    }

    fn enter_scene(&mut self, handle: SceneHandle, template: &SceneTemplate) {
        let Some(scene) = self.scenes.find(handle) else {
            return;
        };
        let options = scene.options.clone();
        let main = scene.main;
        let parent = options
            .parent
            .filter(|parent| self.node(*parent).is_some())
            .unwrap_or_else(|| self.world_root_id());
        let uid = crate::instance::fresh_unique_id();
        let world = self.world_root_id();
        let flat = main
            && template
                .arena
                .get(template.root)
                .is_some_and(crate::scene::flat::stands_in);
        let made = if flat {
            crate::scene::flat::instantiate_into(self.instances_mut(), template, world, uid)
                .map(|content| (world, content))
        } else {
            crate::scene::instantiate(self.instances_mut(), template, parent, uid)
                .map(|root| (root, vec![root]))
        };
        let (root, content) = match made {
            Ok(made) => made,
            Err(error) => {
                let message = format!("{error:?}");
                if let Some(scene) = self.scenes.find_mut(handle) {
                    scene.state = SceneState::Failed;
                    scene.error = Some(message.clone());
                }
                self.scenes.events.push(SceneEvent {
                    handle,
                    key: template.key.clone(),
                    kind: SceneEventKind::Failed(message),
                });
                return;
            }
        };
        if let Some(players) = &options.players {
            self.set_replication_audience(root, Some(players.clone()));
        }
        let streaming = self
            .scenes
            .stream
            .is_some()
            .then(|| crate::scene::live::StreamWatch::new(template.asset_sources()));
        if let Some(scene) = self.scenes.find_mut(handle) {
            scene.state = SceneState::Loaded;
            scene.root = Some(root);
            scene.load_seconds = Some(scene.requested.elapsed().as_secs_f32());
            scene.streaming = streaming;
        }
        self.scenes.events.push(SceneEvent {
            handle,
            key: template.key.clone(),
            kind: SceneEventKind::Loaded,
        });
        if main {
            self.take_over_as_main(handle, &template.key, options.entry.as_deref(), &content);
            self.hide_loading_screen();
        }
    }

    fn take_over_as_main(
        &mut self,
        handle: SceneHandle,
        key: &str,
        entry: Option<&str>,
        content: &[InstanceId],
    ) {
        let others: Vec<SceneHandle> = self
            .scenes
            .loaded
            .iter()
            .filter(|scene| scene.handle != handle && scene.state == SceneState::Loaded)
            .map(|scene| scene.handle)
            .collect();
        for other in others {
            self.unload_scene_keeping(other, content);
        }
        for scene in &mut self.scenes.loaded {
            if scene.handle != handle && scene.state != SceneState::Loading {
                scene.main = false;
            }
        }
        self.places.set_current(key);
        let found = entry.and_then(|name| Some((name, self.entry_named(content, name)?)));
        if let (Some(name), None) = (entry, found) {
            tracing::warn!("Scene {key} has no Object named {name} to arrive at");
        }
        self.places
            .set_arrival(None, None, found.map(|(name, _)| name.to_owned()));
        if let Some((feet, yaw)) = found.and_then(|(_, object)| self.stand_on(object)) {
            for (player, _) in self.data_model.player_records() {
                if let Some(movement) = self
                    .controlled_by(player)
                    .and_then(|object| self.movement_in(object))
                {
                    self.teleport_controller(movement, feet, yaw);
                }
            }
        }
        self.scenes.main_changed = Some((handle, key.to_owned()));
    }

    fn entry_named(&self, content: &[InstanceId], name: &str) -> Option<InstanceId> {
        let arena = self.instances();
        content
            .iter()
            .flat_map(|root| std::iter::once(*root).chain(arena.descendants(*root)))
            .find(|id| {
                arena.object(*id).is_some() && arena.get(*id).is_some_and(|node| node.name == name)
            })
    }

    pub fn instantiate_scene(
        &mut self,
        key: &str,
        parent: Option<InstanceId>,
        pose: Option<(Vec3, Quat)>,
    ) -> Result<InstanceId, String> {
        if let Some(parent) = parent
            && self.node(parent).is_none()
        {
            return Err("the parent to instance into is gone".into());
        }
        let root = match self.scenes.pools.get_mut(key).and_then(Vec::pop) {
            Some(pooled) => {
                self.scenes.pooled.insert(pooled, key.to_owned());
                if let Some(parent) = parent {
                    self.instances_mut()
                        .set_parent(pooled, Some(parent))
                        .map_err(|error| format!("{error:?}"))?;
                }
                pooled
            }
            None => {
                self.check_scene(key)?;
                let template = self.scenes.template_now(key)?;
                self.instance_of_template(&template, parent)?
            }
        };
        if let Some((position, rotation)) = pose {
            self.place_scene_root(root, position, rotation);
        }
        if parent.is_none() {
            let instances = &self.data_model.instances;
            let outside = &mut self.scenes.outside;
            if outside.len() >= 256 {
                outside.retain(|id, _| instances.get(*id).is_some());
            }
            outside.insert(root, key.to_owned());
        }
        Ok(root)
    }

    pub fn scene_origin(&self, id: InstanceId) -> Option<&str> {
        let node = self.node(id)?;
        if node.parent.is_some() {
            return None;
        }
        self.scenes.outside.get(&id).map(String::as_str)
    }

    fn instance_of_template(
        &mut self,
        template: &SceneTemplate,
        parent: Option<InstanceId>,
    ) -> Result<InstanceId, String> {
        let uid = crate::instance::fresh_unique_id();
        let holder = parent.unwrap_or_else(|| self.world_root_id());
        let root = crate::scene::instantiate(self.instances_mut(), template, holder, uid)
            .map_err(|error| format!("{error:?}"))?;
        if parent.is_none() {
            self.instances_mut()
                .set_parent(root, None)
                .map_err(|error| format!("{error:?}"))?;
        }
        Ok(root)
    }

    fn place_scene_root(&mut self, root: InstanceId, position: Vec3, rotation: Quat) {
        let is_object = self
            .node(root)
            .is_some_and(|node| node.class == ClassId::Object);
        if is_object {
            let _ = self.pivot_object(root, crate::instance::object::Pose { position, rotation });
        }
    }

    pub fn pool_scene(&mut self, key: &str, count: usize) -> Result<usize, String> {
        self.check_scene(key)?;
        let template = self.scenes.template_now(key)?;
        let have = self.scenes.pools.get(key).map_or(0, Vec::len);
        for _ in have..count {
            let root = self.instance_of_template(&template, None)?;
            self.scenes
                .pools
                .entry(key.to_owned())
                .or_default()
                .push(root);
        }
        Ok(self.scenes.pools.get(key).map_or(0, Vec::len))
    }

    pub fn pooled_count(&self, key: &str) -> usize {
        self.scenes.pools.get(key).map_or(0, Vec::len)
    }

    pub fn return_to_pool(&mut self, id: InstanceId) -> bool {
        let Some(key) = self.scenes.pooled.remove(&id) else {
            return false;
        };
        if self.instances_mut().set_parent(id, None).is_err() {
            return false;
        }
        self.scenes.pools.entry(key).or_default().push(id);
        true
    }

    fn release_pooled_under(&mut self, root: InstanceId) {
        let arena = self.instances();
        let under: BTreeSet<InstanceId> = self
            .scenes
            .pooled
            .keys()
            .copied()
            .filter(|id| *id == root || arena.is_descendant_of(*id, root))
            .collect();
        self.scenes.pooled.retain(|id, _| !under.contains(id));
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SceneSnapshot {
    pub scenes: Vec<SnapshotScene>,
    pub spawned: Vec<String>,
    #[serde(default)]
    pub blobs: Vec<SnapshotBlob>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SnapshotBlob {
    pub kind: String,
    #[serde(with = "base64_bytes")]
    pub bytes: Vec<u8>,
}

mod base64_bytes {
    use base64::Engine as _;

    pub fn serialize<S: serde::Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(deserializer)?;
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SnapshotScene {
    pub key: String,
    pub main: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub players: Option<Vec<i64>>,
    pub record: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<String>,
}

impl World {
    fn spawned_by_the_game(&self, id: InstanceId) -> bool {
        let arena = self.instances();
        let Some(node) = arena.get(id) else {
            return false;
        };
        if matches!(
            node.class,
            ClassId::Camera | ClassId::Terrain | ClassId::Script | ClassId::ModuleScript
        ) || !node.archivable
        {
            return false;
        }
        !self
            .player_bodies()
            .iter()
            .any(|(_, body)| *body == id || arena.is_descendant_of(*body, id))
    }

    fn subtree_text(
        &mut self,
        root: InstanceId,
        implicit_name: Option<&str>,
        named: &mut std::collections::BTreeSet<(crate::blobs::BlobKind, crate::blobs::BlobHash)>,
    ) -> Result<String, String> {
        self.subtree_value(root, implicit_name, named)
            .map(|json| crate::serialize::json::print(&json))
    }

    fn flat_main_text(
        &mut self,
        key: &str,
        named: &mut std::collections::BTreeSet<(crate::blobs::BlobKind, crate::blobs::BlobHash)>,
    ) -> Result<String, String> {
        let world = self.world_root_id();
        self.instances_mut().ensure_unique_id(world);
        let name = crate::scene::root_name(key);
        let (own, root) = crate::scene::flat::root_node(self.instances(), world, name);
        let unique_of = |id: InstanceId| own.unique_id(id);
        let mut object = crate::serialize::json::subtree_json(
            &own,
            root,
            &crate::serialize::json::WriteSubtree {
                implicit_name: Some(name),
                baseline: None,
                alone: false,
                keep: None,
                templates: None,
            },
            &unique_of,
            &mut |_, made| made.clone(),
            &mut |_, _| crate::blobs::BlobHash::of(&[]),
        )
        .map_err(|error| error.to_string())?;
        let mut children = Vec::new();
        for id in self.flat_main_content(&[]) {
            children.push(self.subtree_value(id, None, named)?);
        }
        object.push("children", crate::serialize::json::Json::Array(children));
        Ok(crate::serialize::json::print(&object))
    }

    fn subtree_value(
        &mut self,
        root: InstanceId,
        implicit_name: Option<&str>,
        named: &mut std::collections::BTreeSet<(crate::blobs::BlobKind, crate::blobs::BlobHash)>,
    ) -> Result<crate::serialize::json::Json, String> {
        let mut ids = vec![root];
        ids.extend(self.instances().descendants(root));
        for id in ids {
            self.instances_mut().ensure_unique_id(id);
        }
        let cache = self.scenes.cache.clone();
        let templates = move |key: &str| cache.get(key).cloned();
        let mut blobs = std::mem::take(&mut self.scenes.blobs);
        let arena = self.instances();
        let unique_of = |id: InstanceId| arena.unique_id(id);
        let written = crate::serialize::json::subtree_json(
            arena,
            root,
            &crate::serialize::json::WriteSubtree {
                implicit_name,
                baseline: None,
                alone: false,
                keep: None,
                templates: Some(&templates),
            },
            &unique_of,
            &mut |_, made| made.clone(),
            &mut |kind, bytes| {
                let hash = blobs.insert(kind, Arc::clone(bytes));
                named.insert((kind, hash));
                hash
            },
        );
        self.scenes.blobs = blobs;
        written.map_err(|error| error.to_string())
    }

    pub fn scene_code_owner(&mut self, id: InstanceId) -> Option<Option<String>> {
        let uid = self.instances().unique_id(id)?;
        let mut cursor = Some(id);
        while let Some(at) = cursor {
            let (link, parent, instance) = {
                let arena = self.instances();
                let node = arena.get(at)?;
                (
                    node.scene.as_deref().map(|link| link.source.clone()),
                    node.parent,
                    arena.unique_id(at),
                )
            };
            if let (Some(source), Some(instance)) = (link, instance) {
                let held = at == id
                    || self.scenes.template_now(&source).map_or(true, |template| {
                        template.contains(crate::scene::source_id(instance, uid))
                    });
                if held {
                    return Some(
                        crate::scene::split_package_key(&source)
                            .map(|(package, _)| package.to_owned()),
                    );
                }
            }
            cursor = parent;
        }
        None
    }

    pub fn snapshot_scenes(&mut self, keys: Option<&[String]>) -> Result<SceneSnapshot, String> {
        let wanted: Vec<(String, bool, Option<Vec<i64>>, InstanceId)> = self
            .scenes
            .loaded
            .iter()
            .filter(|scene| scene.state == SceneState::Loaded)
            .filter(|scene| keys.is_none_or(|keys| keys.contains(&scene.key)))
            .filter_map(|scene| {
                Some((
                    scene.key.clone(),
                    scene.main,
                    scene
                        .options
                        .players
                        .as_ref()
                        .map(|players| players.iter().copied().collect()),
                    scene.root?,
                ))
            })
            .collect();
        let mut snapshot = SceneSnapshot::default();
        let mut named = BTreeSet::new();
        let world = self.world_root_id();
        let roots: Vec<InstanceId> = wanted.iter().map(|(.., root)| *root).collect();
        for (key, main, players, root) in wanted {
            if self.node(root).is_none() {
                continue;
            }
            let holder = roots.iter().any(|other| {
                *other != root && *other != world && self.instances().is_descendant_of(root, *other)
            });
            let (record, inside) = if holder {
                self.instances_mut().ensure_unique_id(root);
                (
                    String::new(),
                    self.instances()
                        .unique_id(root)
                        .map(crate::serialize::json::ids::encode_id),
                )
            } else if root == world {
                (self.flat_main_text(&key, &mut named)?, None)
            } else {
                (
                    self.subtree_text(root, Some(crate::scene::root_name(&key)), &mut named)?,
                    None,
                )
            };
            snapshot.scenes.push(SnapshotScene {
                key,
                main,
                players,
                record,
                inside,
            });
        }
        let flat_main = self
            .main_scene()
            .is_some_and(|scene| scene.root == Some(world));
        if keys.is_none() && !flat_main {
            let world_root = self.world_root_id();
            let roots: Vec<InstanceId> = self
                .scenes
                .loaded
                .iter()
                .filter_map(|scene| scene.root)
                .collect();
            let spawned: Vec<InstanceId> = self
                .instances()
                .children(world_root)
                .into_iter()
                .filter(|id| !roots.contains(id) && self.spawned_by_the_game(*id))
                .collect();
            for id in spawned {
                snapshot
                    .spawned
                    .push(self.subtree_text(id, None, &mut named)?);
            }
        }
        let store = crate::blobs::project_store();
        for (kind, hash) in named {
            if store
                .as_ref()
                .is_some_and(|store| crate::blobs::BlobSource::blob(store, kind, hash).is_ok())
            {
                continue;
            }
            if let Some(bytes) = self.scenes.blobs.0.get(&(kind, hash)) {
                snapshot.blobs.push(SnapshotBlob {
                    kind: kind.extension().to_owned(),
                    bytes: bytes.to_vec(),
                });
            }
        }
        Ok(snapshot)
    }

    fn read_record(
        &mut self,
        text: &str,
        implicit_name: Option<&str>,
    ) -> Result<SceneTemplate, String> {
        let json = crate::serialize::json::parse(text)
            .map_err(|problem| format!("line {}: {}", problem.line, problem.message))?;
        let mut mint = crate::instance::fresh_unique_id;
        let file = crate::serialize::json::read_scene(&json, implicit_name, None, None, &mut mint)
            .map_err(|error| error.to_string())?;
        let mut records: Vec<_> = file.instances.into_iter().map(|read| read.record).collect();
        let blobs = std::mem::take(&mut self.scenes.blobs);
        let resolved = crate::serialize::json::resolve_blobs(
            &mut records,
            &blobs,
            &mut std::collections::HashMap::new(),
        );
        self.scenes.blobs = blobs;
        resolved.map_err(|problem| problem.to_string())?;
        let mut warnings = Vec::new();
        let records = {
            let scenes = &mut self.scenes;
            let mut template_of =
                |key: &str| -> Result<Arc<SceneTemplate>, String> { scenes.template_now(key) };
            crate::scene::expand::expand(records, &mut template_of, "a snapshot", &mut warnings)
        };
        SceneTemplate::new(
            "snapshot".to_owned(),
            Default::default(),
            records,
            Default::default(),
        )
    }

    fn graft_record(
        &mut self,
        built: &SceneTemplate,
        parent: InstanceId,
    ) -> Result<InstanceId, String> {
        self.instances_mut()
            .graft_subtree_keeping_identity(&built.arena, built.root, parent)
            .map_err(|error| format!("{error:?}"))
    }

    pub fn restore_scenes(&mut self, snapshot: &SceneSnapshot) -> Result<Vec<SceneHandle>, String> {
        for blob in &snapshot.blobs {
            let kind = crate::blobs::BlobKind::ALL
                .into_iter()
                .find(|kind| kind.extension() == blob.kind)
                .ok_or_else(|| {
                    format!("a snapshot's blob is of no kind known ('{}')", blob.kind)
                })?;
            self.scenes
                .blobs
                .insert(kind, Arc::from(blob.bytes.as_slice()));
        }
        let mut built_scenes = Vec::with_capacity(snapshot.scenes.len());
        for scene in &snapshot.scenes {
            built_scenes.push(match scene.inside {
                Some(_) => None,
                None => Some(
                    self.read_record(&scene.record, Some(crate::scene::root_name(&scene.key)))?,
                ),
            });
        }
        let mut built_spawned = Vec::with_capacity(snapshot.spawned.len());
        for text in &snapshot.spawned {
            built_spawned.push(self.read_record(text, None)?);
        }
        let replaces_all = snapshot.scenes.iter().any(|scene| scene.main);
        let leaving: Vec<(SceneHandle, String, Option<InstanceId>)> = self
            .scenes
            .loaded
            .iter()
            .filter(|scene| {
                replaces_all || snapshot.scenes.iter().any(|kept| kept.key == scene.key)
            })
            .map(|scene| (scene.handle, scene.key.clone(), scene.root))
            .collect();
        for (handle, key, root) in leaving {
            self.drop_loaded_scene(handle, key, root);
        }
        let world_root = self.world_root_id();
        if replaces_all {
            let spawned: Vec<InstanceId> = self
                .instances()
                .children(world_root)
                .into_iter()
                .filter(|id| self.spawned_by_the_game(*id))
                .collect();
            for id in spawned {
                let _ = self.instances_mut().destroy(id);
            }
        }
        let mut roots = Vec::with_capacity(snapshot.scenes.len());
        for (scene, built) in snapshot.scenes.iter().zip(&built_scenes) {
            roots.push(match built {
                Some(built) => {
                    let root = self.graft_record(built, world_root)?;
                    let flat = scene.main
                        && crate::scene::flat::flatten(self.instances_mut(), world_root, root)
                            .is_some();
                    Some(if flat { world_root } else { root })
                }
                None => None,
            });
        }
        let mut handles = Vec::new();
        for (scene, root) in snapshot.scenes.iter().zip(roots) {
            let root = match (root, scene.inside.as_deref()) {
                (Some(root), _) => root,
                (None, Some(uid)) => crate::serialize::json::ids::decode_id(uid)
                    .and_then(|uid| self.instances().find_by_unique_id(uid))
                    .ok_or_else(|| {
                        format!("scene '{}' is in none of the snapshot's records", scene.key)
                    })?,
                (None, None) => unreachable!("every scene has a record or a holder"),
            };
            let players: Option<BTreeSet<i64>> = scene
                .players
                .as_ref()
                .map(|players| players.iter().copied().collect());
            if let Some(players) = &players {
                self.set_replication_audience(root, Some(players.clone()));
            }
            let handle = self.scenes.handle();
            self.scenes.loaded.push(LoadedScene {
                handle,
                key: scene.key.clone(),
                main: scene.main,
                state: SceneState::Loaded,
                root: Some(root),
                options: LoadOptions {
                    players,
                    ..LoadOptions::default()
                },
                error: None,
                load_seconds: Some(0.0),
                requested: Instant::now(),
                leaving: None,
                streaming: None,
            });
            self.scenes.events.push(SceneEvent {
                handle,
                key: scene.key.clone(),
                kind: SceneEventKind::Loaded,
            });
            if scene.main {
                self.places.set_current(&scene.key);
            }
            handles.push(handle);
        }
        for built in &built_spawned {
            self.graft_record(built, world_root)?;
        }
        Ok(handles)
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use std::sync::Arc;

    use crate::scene::SceneTemplate;
    use crate::scene::live::{LoadOptions, MemoryScenes, SceneSource, SceneState};
    use crate::world::World;

    struct Rooms(MemoryScenes);

    impl SceneSource for Rooms {
        fn keys(&self) -> Vec<String> {
            let mut keys = self.0.keys();
            keys.push("broken".into());
            keys
        }

        fn read(&self, key: &str) -> Result<Arc<SceneTemplate>, String> {
            if key == "broken" {
                return Err("its file is torn".into());
            }
            self.0.read(key)
        }
    }

    fn world() -> World {
        let blobs = crate::blobs::MemoryBlobs::default();
        let kitchen = r#"{ "class": "Folder", "attributes": { "Cozy": true }, "tags": [ "Warm" ],
            "children": [ { "class": "Object", "name": "Floor" } ] }"#;
        let hall = r#"{ "class": "Folder", "attributes": { "Long": true },
            "children": [ { "class": "Object", "name": "Floor" } ] }"#;
        let source = MemoryScenes::new()
            .with(SceneTemplate::from_json("kitchen", kitchen, &blobs).unwrap())
            .with(SceneTemplate::from_json("hall", hall, &blobs).unwrap())
            .with(SceneTemplate::from_json("loading", r#"{ "class": "Folder" }"#, &blobs).unwrap());
        let mut world = World::new();
        world.set_scene_source(Arc::new(Rooms(source)));
        world
    }

    fn settle(world: &mut World) {
        for _ in 0..2000 {
            world.step_scenes();
            if !world
                .loaded_scenes()
                .iter()
                .any(|scene| scene.state == SceneState::Loading)
            {
                break;
            }
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
        }
        world.step_scenes();
    }

    #[test]
    fn read_failure_aborts_load_after_ready_request() {
        let mut world = world();
        let handle = world.load_scene("broken", LoadOptions::default()).unwrap();
        for _ in 0..200 {
            assert!(!world.scene_ready("broken"));
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
        }
        world.step_scenes();
        let scene = world.loaded_scene(handle).expect("still held, as failed");
        assert_eq!(scene.state, SceneState::Failed);
        assert_eq!(scene.error.as_deref(), Some("its file is torn"));
    }

    #[test]
    fn latest_level_change_wins() {
        let mut world = world();
        world.preload_scene("kitchen").unwrap();
        world.preload_scene("hall").unwrap();
        while !(world.scene_ready("kitchen") && world.scene_ready("hall")) {
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
        }
        let kitchen = world
            .change_scene("kitchen", LoadOptions::default())
            .unwrap();
        let hall = world.change_scene("hall", LoadOptions::default()).unwrap();
        settle(&mut world);
        assert!(
            world.loaded_scene(kitchen).is_none(),
            "the earlier change was called off"
        );
        let keys: Vec<(&str, bool)> = world
            .loaded_scenes()
            .iter()
            .map(|scene| (scene.key.as_str(), scene.main))
            .collect();
        assert_eq!(keys, [("hall", true)]);
        assert!(
            world
                .loaded_scene(hall)
                .is_some_and(|scene| scene.is_loaded())
        );
    }

    #[test]
    fn parent_unload_removes_nested_scenes() {
        let mut world = world();
        let kitchen = world.load_scene("kitchen", LoadOptions::default()).unwrap();
        settle(&mut world);
        let root = world
            .loaded_scene(kitchen)
            .and_then(|scene| scene.root)
            .unwrap();
        let hall = world
            .load_scene(
                "hall",
                LoadOptions {
                    parent: Some(root),
                    ..LoadOptions::default()
                },
            )
            .unwrap();
        settle(&mut world);
        assert!(
            world
                .loaded_scene(hall)
                .is_some_and(|scene| scene.is_loaded())
        );
        world.unload_scene(kitchen);
        settle(&mut world);
        assert!(
            world.loaded_scene(hall).is_none(),
            "the inner scene went with its root"
        );
        let told = world.scene_events().since(0).any(|event| {
            event.handle == hall && event.kind == crate::scene::live::SceneEventKind::Unloaded
        });
        assert!(told, "its unload was told");
    }

    #[test]
    fn client_follows_server_level_change() {
        let mut server = world();
        server.change_scene("hall", LoadOptions::default()).unwrap();
        settle(&mut server);
        assert_eq!(server.places().current_key(), "hall");
        let mut client = World::new_with_context(crate::datamodel::RuntimeContext::Client);
        client.places_mut().set_current("kitchen");
        client.apply_scene_snapshot(&server.scene_snapshot(), &[]);
        assert_eq!(client.places().current_key(), "hall");
    }

    #[test]
    fn cancelled_change_of_level_hides_loading_screen() {
        let mut world = world();
        world.add_player_standing(7, "Ada", glam::Vec3::ZERO);
        world.set_loading_screen(Some("loading".into()));
        let showing = |world: &World| {
            world.instances().iter().any(|node| {
                world
                    .instances()
                    .full_name(node.id)
                    .is_some_and(|name| name.ends_with("Ada.UI.loading"))
            })
        };
        let handle = world
            .change_scene("kitchen", LoadOptions::default())
            .unwrap();
        assert!(showing(&world), "the loading screen shows");
        world.unload_scene(handle);
        assert!(!showing(&world), "and goes when the change is called off");
    }

    fn child(world: &World, name: &str) -> Option<crate::instance::InstanceId> {
        world
            .instances()
            .find_first_child(world.world_root_id(), name, false)
    }

    fn folder(
        world: &mut World,
        name: &str,
        parent: crate::instance::InstanceId,
    ) -> crate::instance::InstanceId {
        let id = world.instances_mut().allocate(
            crate::instance::ClassId::Folder,
            name,
            crate::instance::InstanceComponent::None,
        );
        world.instances_mut().set_parent(id, Some(parent)).unwrap();
        id
    }

    #[test]
    fn adopt_flattens_folder_root() {
        let mut world = World::new();
        let world_root = world.world_root_id();
        let root = folder(&mut world, "kitchen", world_root);
        let floor = folder(&mut world, "Floor", root);
        world
            .instances_mut()
            .set_attribute(root, "Rooms", crate::reflection::Variant::Int(2))
            .unwrap();
        let handle = world.adopt_main_scene("kitchen").unwrap();
        assert!(world.node(root).is_none());
        assert_eq!(
            world.node(floor).and_then(|node| node.parent),
            Some(world_root)
        );
        assert_eq!(
            world.main_scene().and_then(|scene| scene.root),
            Some(world_root)
        );
        assert_eq!(world.scene_of(floor), Some(handle));
        assert_eq!(
            world.instances().attributes(world_root).get("Rooms"),
            Some(&crate::reflection::Variant::Int(2))
        );
    }

    #[test]
    fn adopt_keeps_object_root() {
        let mut world = World::new();
        let world_root = world.world_root_id();
        let crate_root =
            world.spawn_under(crate::world_api::Object::empty().named("Crate"), world_root);
        world.adopt_main_scene("props/Crate").unwrap();
        assert_eq!(
            world.main_scene().and_then(|scene| scene.root),
            Some(crate_root)
        );
        assert!(child(&world, "Crate").is_some());
    }

    #[test]
    fn change_replaces_flat_main_content() {
        let mut world = world();
        world.add_player_standing(7, "Ada", glam::Vec3::ZERO);
        let body = child(&world, "Ada").unwrap();
        world
            .change_scene("kitchen", LoadOptions::default())
            .unwrap();
        settle(&mut world);
        let first = child(&world, "Floor").expect("the level's content is World's");
        assert!(child(&world, "kitchen").is_none());
        let world_root = world.world_root_id();
        let debris = folder(&mut world, "Debris", world_root);

        world.change_scene("hall", LoadOptions::default()).unwrap();
        settle(&mut world);
        assert!(world.node(first).is_none());
        assert!(
            world.node(debris).is_none(),
            "what the level spawned goes with it"
        );
        let floors = world
            .instances()
            .children(world_root)
            .into_iter()
            .filter(|id| world.node(*id).is_some_and(|node| node.name == "Floor"))
            .count();
        assert_eq!(floors, 1);
        assert!(world.node(body).is_some(), "a player's body stays");
        assert!(child(&world, "Camera").is_some());
        assert_eq!(world.places().current_key(), "hall");
        let attributes: Vec<String> = world
            .instances()
            .attributes(world_root)
            .keys()
            .cloned()
            .collect();
        assert_eq!(
            attributes,
            ["Long"],
            "World has the hall's root's attributes, not the kitchen's"
        );
        assert!(world.node(world_root).unwrap().tags.is_empty());
    }

    #[test]
    fn unload_flat_main_keeps_other_scenes() {
        let mut world = world();
        let main = world
            .change_scene("kitchen", LoadOptions::default())
            .unwrap();
        settle(&mut world);
        let hall = world.load_scene("hall", LoadOptions::default()).unwrap();
        settle(&mut world);
        let hall_root = world
            .loaded_scene(hall)
            .and_then(|scene| scene.root)
            .unwrap();
        let floor = child(&world, "Floor").unwrap();
        assert_eq!(world.scene_of(floor), Some(main));

        world.unload_scene(main);
        settle(&mut world);
        assert!(world.node(floor).is_none());
        assert!(world.node(hall_root).is_some());
        assert!(
            world
                .instances()
                .find_first_child(hall_root, "Floor", false)
                .is_some()
        );
        assert!(child(&world, "Camera").is_some());
        let world_root = world.world_root_id();
        assert!(
            world.instances().attributes(world_root).is_empty(),
            "the root's attributes went with it"
        );
        assert!(world.node(world_root).unwrap().tags.is_empty());
    }

    #[test]
    fn snapshot_restores_flat_main() {
        let mut world = world();
        world
            .change_scene("kitchen", LoadOptions::default())
            .unwrap();
        settle(&mut world);
        let world_root = world.world_root_id();
        folder(&mut world, "Debris", world_root);
        world
            .instances_mut()
            .set_attribute(world_root, "Visits", crate::reflection::Variant::Int(2))
            .unwrap();
        let snapshot = world.snapshot_scenes(None).unwrap();
        assert!(
            snapshot.spawned.is_empty(),
            "World's content is the main scene's"
        );

        world.change_scene("hall", LoadOptions::default()).unwrap();
        settle(&mut world);
        let floor = child(&world, "Floor").unwrap();
        let handles = world.restore_scenes(&snapshot).unwrap();
        assert!(world.node(floor).is_none(), "the hall's floor went");
        let restored = child(&world, "Floor").expect("the kitchen's floor is World's");
        assert!(child(&world, "Debris").is_some());
        assert!(child(&world, "kitchen").is_none());
        assert_eq!(world.scene_of(restored), handles.first().copied());
        assert_eq!(
            world.main_scene().and_then(|scene| scene.root),
            Some(world_root)
        );
        let attributes: Vec<String> = world
            .instances()
            .attributes(world_root)
            .keys()
            .cloned()
            .collect();
        assert_eq!(attributes, ["Cozy", "Visits"]);
        assert!(world.node(world_root).unwrap().tags.contains("Warm"));
    }
}
