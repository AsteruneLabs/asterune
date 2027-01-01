use crate::instance::ClassId;
use crate::world::model::World;

#[derive(Clone, Debug, PartialEq)]
pub struct MenuEntry {
    pub id: String,
    pub text: String,
    pub order: f64,
    pub owner: Option<String>,
}

#[derive(Debug, Default)]
pub struct MenuState {
    entries: Vec<MenuEntry>,
    pressed: Vec<String>,
    presses: crate::world::EventLog<String>,
    loading_screen: Option<String>,
    loading_shown: Vec<crate::instance::InstanceId>,
}

impl World {
    pub fn add_menu_entry(&mut self, entry: MenuEntry) {
        self.menu.entries.retain(|existing| existing.id != entry.id);
        self.menu.entries.push(entry);
    }

    pub fn remove_menu_entry(&mut self, id: &str) -> bool {
        let before = self.menu.entries.len();
        self.menu.entries.retain(|entry| entry.id != id);
        self.menu.entries.len() != before
    }

    pub fn remove_menu_entries_of(&mut self, feature: &str) {
        self.menu
            .entries
            .retain(|entry| entry.owner.as_deref() != Some(feature));
    }

    fn feature_present(&self, feature: &str) -> bool {
        let (package, name) = feature.split_once(':').unwrap_or((feature, ""));
        let (scope, package_name) = package.split_once('/').unwrap_or((package, ""));
        crate::layout::GAME_ROOTS.iter().any(|root| {
            let instances = self.instances();
            ClassId::from_name(root)
                .and_then(|class| self.data_model.get_service(class))
                .and_then(|service| {
                    instances.find_first_child(service, super::features::FEATURES_FOLDER, false)
                })
                .and_then(|folder| instances.find_first_child(folder, scope, false))
                .and_then(|folder| instances.find_first_child(folder, package_name, false))
                .and_then(|folder| instances.find_first_child(folder, name, false))
                .is_some()
        })
    }

    pub fn menu_entries(&mut self) -> Vec<MenuEntry> {
        let gone: Vec<String> = self
            .menu
            .entries
            .iter()
            .filter_map(|entry| entry.owner.clone())
            .filter(|owner| !self.feature_present(owner))
            .collect();
        for owner in gone {
            self.remove_menu_entries_of(&owner);
        }
        self.menu_entries_now()
    }

    pub fn menu_entries_now(&self) -> Vec<MenuEntry> {
        let mut entries: Vec<MenuEntry> = self
            .menu
            .entries
            .iter()
            .filter(|entry| {
                entry
                    .owner
                    .as_deref()
                    .is_none_or(|owner| self.feature_present(owner))
            })
            .cloned()
            .collect();
        entries.sort_by(|a, b| {
            a.order
                .total_cmp(&b.order)
                .then_with(|| a.text.cmp(&b.text))
        });
        entries
    }

    pub fn press_menu_entry(&mut self, id: &str) {
        if self.menu.entries.iter().any(|entry| entry.id == id) {
            self.menu.pressed.push(id.to_owned());
            self.menu.presses.push(id.to_owned());
        }
    }

    pub fn menu_presses(&self) -> &crate::world::EventLog<String> {
        &self.menu.presses
    }

    pub(crate) fn begin_frame_menu(&mut self) {
        self.menu.presses.begin_frame();
    }

    pub fn take_pressed_menu_entries(&mut self) -> Vec<String> {
        std::mem::take(&mut self.menu.pressed)
    }

    pub fn set_loading_screen(&mut self, scene: Option<String>) {
        self.menu.loading_screen = scene;
    }

    pub fn loading_screen(&self) -> Option<&str> {
        self.menu.loading_screen.as_deref()
    }

    pub(crate) fn show_loading_screen(&mut self) {
        let Some(scene) = self.menu.loading_screen.clone() else {
            return;
        };
        if self.data_model.context() == crate::datamodel::RuntimeContext::Client
            || !self.menu.loading_shown.is_empty()
        {
            return;
        }
        let Some(players) = self.data_model.get_service(ClassId::Players) else {
            return;
        };
        for player in self.instances().children(players) {
            if self
                .instances()
                .get(player)
                .is_none_or(|node| node.class != ClassId::Player)
            {
                continue;
            }
            let Ok(ui) = crate::gui::setup_player_ui(self.instances_mut(), player) else {
                continue;
            };
            match self.instantiate_scene(&scene, Some(ui), None) {
                Ok(shown) => self.menu.loading_shown.push(shown),
                Err(error) => tracing::warn!(%scene, %error, "the loading screen did not show"),
            }
        }
    }

    pub(crate) fn hide_loading_screen(&mut self) {
        for shown in std::mem::take(&mut self.menu.loading_shown) {
            if self.instances().get(shown).is_some() {
                let _ = self.instances_mut().destroy(shown);
            }
        }
    }
}
