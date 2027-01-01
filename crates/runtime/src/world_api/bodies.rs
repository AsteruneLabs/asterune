use super::{Handle, Object, WorldEdit, WorldRead};
use crate::world::engine_ui::MenuEntry;

impl WorldEdit<'_> {
    pub fn add_menu_entry(&mut self, id: &str, text: &str, order: f64) {
        self.world.add_menu_entry(MenuEntry {
            id: id.to_owned(),
            text: text.to_owned(),
            order,
            owner: None,
        });
    }

    pub fn remove_menu_entry(&mut self, id: &str) -> bool {
        self.world.remove_menu_entry(id)
    }
}

impl WorldRead<'_> {
    pub fn objects_with<C: super::Builtin>(&self) -> Vec<Handle<Object>> {
        let scene = self.world.scene_id();
        self.world
            .instances()
            .builtin_ids(C::KIND)
            .iter()
            .filter(|id| self.world.world_object(**id).is_some())
            .map(|id| Handle::new(scene, *id))
            .collect()
    }

    pub fn menu_presses_since(&self, cursor: u64) -> (Vec<String>, u64) {
        let log = self.world.menu_presses();
        (log.since(cursor).cloned().collect(), log.end())
    }
}
