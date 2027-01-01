use super::{Handle, Instance, Object, WorldEdit, WorldRead};
use crate::instance::ClassId;
use crate::world::World;

fn local_player_id(world: &World) -> Option<i64> {
    world.local_player_id()
}

fn player_ui(world: &World, player_id: i64) -> Option<Handle<Instance>> {
    let player = world.data_model.player_instance(player_id)?;
    let ui = world
        .instances()
        .find_first_child_of_class(player, ClassId::PlayerUI, false)?;
    Some(Handle::new(world.scene_id(), ui))
}

fn players(world: &World) -> Vec<i64> {
    let mut players: Vec<i64> = world
        .data_model
        .player_instances()
        .map(|(id, _)| id)
        .collect();
    players.sort_unstable();
    players
}

fn player_name(world: &World, player_id: i64) -> Option<String> {
    let player = world.data_model.player_instance(player_id)?;
    world.instances().get(player).map(|node| node.name.clone())
}

macro_rules! player_reads {
    () => {
        pub fn players(&self) -> Vec<i64> {
            players(self.world)
        }

        pub fn player_name(&self, player_id: i64) -> Option<String> {
            player_name(self.world, player_id)
        }

        pub fn local_player_id(&self) -> Option<i64> {
            local_player_id(self.world)
        }

        pub fn local_players(&self) -> Vec<i64> {
            self.world.local_players()
        }

        pub fn player_instance(&self, player_id: i64) -> Option<Handle<Instance>> {
            self.world
                .data_model
                .player_instance(player_id)
                .map(|id| Handle::new(self.world.scene_id(), id))
        }

        pub fn body(&self, player_id: i64) -> Option<Handle<Object>> {
            self.world
                .player_body(player_id)
                .map(|id| Handle::new(self.world.scene_id(), id))
        }

        pub fn session_status(&self) -> crate::session::SessionStatus {
            self.world.session_status().clone()
        }

        pub fn client_settings(&self) -> &serde_json::Value {
            self.world.client_settings()
        }

        pub fn menu_entries(&self) -> Vec<crate::world::engine_ui::MenuEntry> {
            self.world.menu_entries_now()
        }

        pub fn input_bindings(&self) -> Vec<crate::input_actions::BindingSlot> {
            self.world.input_bindings().bindings()
        }

        pub fn input_device(&self) -> crate::input_actions::Device {
            self.world.input_device()
        }

        pub fn input_touch_controls(&self) -> Vec<(String, usize, crate::input_actions::Mapping)> {
            self.world.input_bindings().touch_controls()
        }

        pub fn pad_family(&self) -> crate::input_actions::PadFamily {
            self.world.pad_family()
        }

        pub fn key_glyph(&self, key: crate::world_api::KeyCode) -> crate::input_actions::Glyph {
            self.world.key_glyph(key.0)
        }

        pub fn player_ui(&self, player_id: i64) -> Option<Handle<Instance>> {
            player_ui(self.world, player_id)
        }
    };
}

impl WorldRead<'_> {
    player_reads!();
}

impl WorldEdit<'_> {
    player_reads!();

    pub fn request_core_action(&mut self, action: crate::session::CoreActionRequest) {
        self.world.request_core_action(action);
    }

    pub fn console_commands(&self) -> Vec<crate::native::ConsoleCommand> {
        self.world
            .native
            .as_ref()
            .map(|native| native.console_commands().to_vec())
            .unwrap_or_default()
    }

    pub fn request_core_setting(&mut self, request: crate::session::CoreSettingRequest) {
        self.world.request_core_setting(request);
    }

    pub fn press_menu_entry(&mut self, id: &str) {
        self.world.press_menu_entry(id);
    }

    pub fn rebind_input(
        &mut self,
        binding: &str,
        source: crate::input_actions::InputSource,
    ) -> Result<(), String> {
        self.world.rebind_input(binding, source)
    }

    pub fn reset_input_bindings(&mut self, binding: Option<&str>) {
        self.world.reset_input_bindings(binding);
    }

    pub fn set_touch_input(&mut self, context: &str, mapping: usize, value: glam::Vec3) {
        self.world.set_touch_input(context, mapping, value);
    }

    pub fn pivot_object(
        &mut self,
        object: Handle<Object>,
        transform: super::Transform,
    ) -> Result<(), super::WorldError> {
        self.object_mut(object)?.pivot_to(transform)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlayerId(pub i64);

impl PlayerId {
    pub fn get(self) -> i64 {
        self.0
    }
}
