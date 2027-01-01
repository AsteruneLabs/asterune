use super::{WorldEdit, WorldRead};
use crate::input::InputState;
use crate::world::{ControlError, ControlIntent, World};

fn intent(world: &World) -> ControlIntent {
    world.control_intent()
}

impl WorldRead<'_> {
    pub fn control_intent(&self) -> ControlIntent {
        intent(self.world)
    }

    pub fn input(&self) -> &InputState {
        self.world.input()
    }

    pub fn default_controls_enabled(&self) -> bool {
        self.world.default_controls_enabled()
    }
}

impl WorldEdit<'_> {
    pub fn control_intent(&self) -> ControlIntent {
        intent(self.world)
    }

    pub fn input(&self) -> &InputState {
        self.world.input()
    }

    pub fn default_controls_enabled(&self) -> bool {
        self.world.default_controls_enabled()
    }

    pub fn set_default_controls_enabled(&mut self, enabled: bool) {
        self.world.set_default_controls_enabled(enabled);
    }

    pub fn move_character(
        &mut self,
        direction: super::Vec3,
        camera_relative: bool,
    ) -> Result<(), ControlError> {
        self.world.move_character(direction, camera_relative)
    }

    pub fn set_jump(&mut self, jump: bool) {
        self.world.set_jump(jump);
    }

    pub fn move_local_player(
        &mut self,
        player: i64,
        direction: super::Vec3,
        camera_relative: bool,
    ) -> Result<(), ControlError> {
        self.world
            .move_local_player(player, direction, camera_relative)
    }

    pub fn set_local_player_jump(&mut self, player: i64, jump: bool) {
        self.world.set_local_player_jump(player, jump);
    }

    pub fn local_player_pad(&self, player: i64) -> Option<u8> {
        self.world.local_player_pad(player)
    }
}
