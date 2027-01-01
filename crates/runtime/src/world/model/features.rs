use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::datamodel::RuntimeContext;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::model::World;

pub const FEATURES_FOLDER: &str = "Features";

#[derive(Clone, Debug)]
pub struct FeatureContent {
    /// `@scope/name`.
    pub package: String,
    pub ui: Vec<String>,
    pub slots: Vec<String>,
    pub astx: Arc<Vec<u8>>,
}

#[derive(Clone, Debug, Default)]
struct Active {
    mounted: Vec<InstanceId>,
    ui: BTreeMap<InstanceId, Vec<InstanceId>>,
}

#[derive(Clone, Debug, Default)]
pub struct FeatureState {
    catalog: BTreeMap<String, FeatureContent>,
    project: Vec<String>,
    scenes: BTreeMap<String, Vec<String>>,
    active: BTreeMap<String, Active>,
    problems: Vec<String>,
    settled_from: Option<(Vec<(String, bool)>, Vec<InstanceId>)>,
    copies: BTreeMap<String, Vec<(ClassId, InstanceId)>>,
}

impl World {
    pub fn set_features(
        &mut self,
        catalog: BTreeMap<String, FeatureContent>,
        project: Vec<String>,
        scenes: BTreeMap<String, Vec<String>>,
    ) {
        self.features.catalog = catalog;
        self.features.project = project;
        self.features.scenes = scenes;
        self.features.settled_from = None;
        self.set_feature_copies_aside();
    }

    fn set_feature_copies_aside(&mut self) {
        for root in crate::layout::GAME_ROOTS {
            let Some(class) = ClassId::from_name(root) else {
                continue;
            };
            let Some(service) = self.data_model.get_service(class) else {
                continue;
            };
            let Some(folders) = self
                .instances()
                .find_first_child(service, FEATURES_FOLDER, false)
            else {
                continue;
            };
            let arena = self.instances();
            let mut found = Vec::new();
            for scope in arena.children(folders) {
                for package in arena.children(scope) {
                    for feature in arena.children(package) {
                        let name = |id| {
                            arena
                                .get(id)
                                .map(|node| node.name.clone())
                                .unwrap_or_default()
                        };
                        let key = format!("{}/{}:{}", name(scope), name(package), name(feature));
                        if self.features.active.contains_key(&key) {
                            continue;
                        }
                        found.push((key, feature));
                    }
                }
            }
            for (key, folder) in found {
                let _ = self.instances_mut().set_parent(folder, None);
                self.features
                    .copies
                    .entry(key)
                    .or_default()
                    .push((class, folder));
            }
        }
    }

    pub fn active_features(&self) -> Vec<&str> {
        self.features.active.keys().map(String::as_str).collect()
    }

    pub fn feature_problems(&self) -> &[String] {
        &self.features.problems
    }

    fn players_now(&self) -> Vec<InstanceId> {
        let Some(players) = self.data_model.get_service(ClassId::Players) else {
            return Vec::new();
        };
        self.instances()
            .children(players)
            .into_iter()
            .filter(|id| {
                self.instances()
                    .get(*id)
                    .is_some_and(|node| node.class == ClassId::Player)
            })
            .collect()
    }

    fn wanted_features(&self) -> (Vec<String>, Vec<String>) {
        let mut asked: Vec<(String, String)> = Vec::new();
        let loaded: Vec<_> = self
            .loaded_scenes()
            .iter()
            .filter(|scene| scene.state == crate::scene::live::SceneState::Loaded)
            .collect();
        let main_list = loaded
            .iter()
            .find(|scene| scene.main)
            .and_then(|scene| self.features.scenes.get(&scene.key));
        match main_list {
            Some(list) => asked.extend(
                list.iter()
                    .map(|feature| (feature.clone(), "the main scene".to_owned())),
            ),
            None => asked.extend(
                self.features
                    .project
                    .iter()
                    .map(|feature| (feature.clone(), "the project".to_owned())),
            ),
        }
        for scene in loaded.iter().filter(|scene| !scene.main) {
            for feature in self.features.scenes.get(&scene.key).into_iter().flatten() {
                asked.push((feature.clone(), format!("the scene {}", scene.key)));
            }
        }
        let mut problems = Vec::new();
        let mut known: Vec<(String, String)> = Vec::new();
        for (feature, source) in asked {
            if known.iter().any(|(seen, _)| *seen == feature) {
                continue;
            }
            if !self.features.catalog.contains_key(&feature) {
                problems.push(format!(
                    "{source} asks for {feature}, which no package of this game has"
                ));
                continue;
            }
            known.push((feature, source));
        }
        let mut slots: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
        let mut on = vec![false; known.len()];
        for (index, (feature, source)) in known.iter().enumerate().rev() {
            let claims = &self.features.catalog[feature].slots;
            let beaten: Vec<(&str, &str, &str)> = claims
                .iter()
                .filter_map(|slot| {
                    slots
                        .get(slot.as_str())
                        .map(|(holder, from)| (slot.as_str(), *holder, *from))
                })
                .collect();
            if let Some((slot, holder, holder_source)) = beaten.first() {
                problems.push(format!(
                    "{feature} ({source}) and {holder} ({holder_source}) both claim \"{slot}\": {holder} wins"
                ));
                continue;
            }
            for slot in claims {
                slots.insert(slot, (feature, source));
            }
            on[index] = true;
        }
        let wanted = known
            .into_iter()
            .zip(on)
            .filter_map(|((feature, _), on)| on.then_some(feature))
            .collect();
        (wanted, problems)
    }

    pub fn settle_features(&mut self) {
        if self.features.catalog.is_empty() && self.features.active.is_empty() {
            return;
        }
        if self.data_model.context() == RuntimeContext::Client {
            return;
        }
        let scenes: Vec<(String, bool)> = self
            .loaded_scenes()
            .iter()
            .filter(|scene| scene.state == crate::scene::live::SceneState::Loaded)
            .map(|scene| (scene.key.clone(), scene.main))
            .collect();
        let players = self.players_now();
        let from = (scenes, players.clone());
        if self.features.settled_from.as_ref() == Some(&from) {
            return;
        }
        self.features.settled_from = Some(from);
        let (wanted, problems) = self.wanted_features();
        for problem in problems
            .iter()
            .filter(|problem| !self.features.problems.contains(problem))
        {
            tracing::warn!("{problem}");
        }
        self.features.problems = problems;
        let wanted_set: BTreeSet<&String> = wanted.iter().collect();
        let stopping: Vec<String> = self
            .features
            .active
            .keys()
            .filter(|feature| !wanted_set.contains(feature))
            .cloned()
            .collect();
        for feature in stopping {
            self.stop_feature(&feature);
        }
        for feature in &wanted {
            if !self.features.active.contains_key(feature) {
                self.start_feature(feature);
            }
        }
        for feature in wanted {
            self.give_feature_ui(&feature, &players);
        }
    }

    fn start_feature(&mut self, feature: &str) {
        let Some(content) = self.features.catalog.get(feature).cloned() else {
            return;
        };
        let mut active = Active::default();
        match crate::serialize::load_astx(&content.astx) {
            Ok(arena) => {
                let data_model = arena
                    .iter()
                    .find(|node| node.parent.is_none())
                    .map(|node| node.id);
                for service in data_model
                    .map(|root| arena.children(root))
                    .unwrap_or_default()
                {
                    let Some(node) = arena.get(service) else {
                        continue;
                    };
                    if !crate::layout::GAME_ROOTS.contains(&node.name.as_str())
                        || arena.children(service).is_empty()
                    {
                        continue;
                    }
                    let Some(target) = self.data_model.get_service(node.class) else {
                        continue;
                    };
                    let home = self.feature_home(target, feature);
                    self.put_feature_copies(feature, node.class, home);
                    crate::game::merge_into(self, &arena, service, home, feature, "", &|_| false);
                    active.mounted.push(home);
                }
            }
            Err(error) => tracing::warn!(%feature, ?error, "a feature's content did not load"),
        }
        self.features.active.insert(feature.to_owned(), active);
    }

    fn give_feature_ui(&mut self, feature: &str, players: &[InstanceId]) {
        let Some(content) = self.features.catalog.get(feature).cloned() else {
            return;
        };
        if content.ui.is_empty() {
            return;
        }
        for player in players {
            if self
                .features
                .active
                .get(feature)
                .is_some_and(|active| active.ui.contains_key(player))
            {
                continue;
            }
            let Ok(ui) = crate::gui::setup_player_ui(self.instances_mut(), *player) else {
                continue;
            };
            let mut given = Vec::new();
            for scene in &content.ui {
                let key = format!("{}:{scene}", content.package);
                match self.instantiate_scene(&key, Some(ui), None) {
                    Ok(root) => given.push(root),
                    Err(error) => {
                        tracing::warn!(%feature, scene = %key, %error, "a feature's UI did not load")
                    }
                }
            }
            if let Some(active) = self.features.active.get_mut(feature) {
                active.ui.insert(*player, given);
            }
        }
    }

    fn stop_feature(&mut self, feature: &str) {
        let Some(active) = self.features.active.remove(feature) else {
            return;
        };
        for id in active
            .mounted
            .into_iter()
            .chain(active.ui.into_values().flatten())
        {
            if self.instances().get(id).is_some() {
                let _ = self.instances_mut().destroy(id);
            }
        }
        self.remove_menu_entries_of(feature);
    }

    fn put_feature_copies(&mut self, feature: &str, class: ClassId, home: InstanceId) {
        let kept: Vec<InstanceId> = self
            .features
            .copies
            .get(feature)
            .into_iter()
            .flatten()
            .filter(|(root, _)| *root == class)
            .map(|(_, folder)| *folder)
            .collect();
        for folder in kept {
            let Ok(copy) = self.instances_mut().clone_subtree(folder) else {
                continue;
            };
            for child in self.instances().children(copy) {
                let _ = self.instances_mut().set_parent(child, Some(home));
            }
            let _ = self.instances_mut().destroy(copy);
        }
    }

    fn feature_home(&mut self, root: InstanceId, feature: &str) -> InstanceId {
        let (package, name) = feature.split_once(':').unwrap_or((feature, ""));
        let (scope, package_name) = package.split_once('/').unwrap_or((package, ""));
        let folders = self.child_folder(root, FEATURES_FOLDER);
        let scope = self.child_folder(folders, scope);
        let package = self.child_folder(scope, package_name);
        self.child_folder(package, name)
    }

    fn child_folder(&mut self, parent: InstanceId, name: &str) -> InstanceId {
        if let Some(found) = self.instances().find_first_child(parent, name, false) {
            return found;
        }
        let id = self
            .instances_mut()
            .allocate(ClassId::Folder, name, InstanceComponent::None);
        let _ = self.instances_mut().set_parent(id, Some(parent));
        id
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use super::FeatureContent;
    use crate::world::World;

    fn feature(slots: &[&str]) -> FeatureContent {
        FeatureContent {
            package: "@me/kit".into(),
            ui: Vec::new(),
            slots: slots.iter().map(|slot| (*slot).to_owned()).collect(),
            astx: Arc::new(crate::serialize::save_astx(World::new().instances()).unwrap()),
        }
    }

    fn world(project: &[&str], main: Option<&[&str]>) -> World {
        let mut world = World::new();
        let catalog = BTreeMap::from([
            ("@me/kit:a".to_owned(), feature(&["x"])),
            ("@me/kit:b".to_owned(), feature(&["x", "y"])),
            ("@me/kit:c".to_owned(), feature(&["y"])),
        ]);
        let names = |list: &[&str]| {
            list.iter()
                .map(|name| format!("@me/kit:{name}"))
                .collect::<Vec<_>>()
        };
        let scenes = main
            .map(|list| ("main".to_owned(), names(list)))
            .into_iter()
            .collect();
        world.set_features(catalog, names(project), scenes);
        let root = world.world_root_id();
        world.note_main_scene("main", root);
        world.settle_features();
        world
    }

    #[test]
    fn slot_conflict_disables_only_competing_feature() {
        let world = world(&["a", "b", "c"], None);
        assert_eq!(
            world.active_features(),
            ["@me/kit:a", "@me/kit:c"],
            "{:?}",
            world.feature_problems()
        );
    }

    #[test]
    fn empty_feature_list_disables_project_features() {
        assert_eq!(world(&["a"], None).active_features(), ["@me/kit:a"]);
        assert!(world(&["a"], Some(&[])).active_features().is_empty());
    }
}
