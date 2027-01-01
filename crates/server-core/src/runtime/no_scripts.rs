use asterune_game_core::WorldRef;
use asterune_game_core::instance::InstanceId;

pub(crate) struct Scripts {
    world: WorldRef,
}

impl Scripts {
    pub(crate) fn new(world: WorldRef) -> Self {
        Self { world }
    }

    pub(crate) fn close(&self) {}

    pub(crate) fn close_pending(&self) -> bool {
        false
    }

    pub(crate) fn step(&self, _dt: f32) {}

    pub(crate) fn step_simulation(&self, _dt: f32) {}

    pub(crate) fn fire_player_joining(&self, player_id: i64) {
        self.world.borrow_mut().note_player_joining(player_id);
    }

    pub(crate) fn fire_player_added(&self, player_id: i64) {
        self.world.borrow_mut().note_player_joined(player_id);
    }

    pub(crate) fn fire_player_removing(&self, player_id: i64) {
        self.world.borrow_mut().note_player_leaving(player_id);
    }

    pub(crate) fn set_network_stats(
        &self,
        stats: asterune_game_core::session::NetworkRuntimeStats,
    ) {
        self.world.borrow_mut().set_network_stats(stats);
    }

    pub(crate) fn used_memory(&self) -> usize {
        0
    }

    pub(crate) fn request_prompt_hold(&self, prompt: InstanceId, player: i64, holding: bool) {
        let mut world = self.world.borrow_mut();
        let now = world.clock();
        if holding {
            world.request_prompt_hold(prompt, player, now);
        } else if world.prompt_holder(prompt) == Some(player) {
            world.end_prompt_hold(prompt);
        }
    }

    pub(crate) fn fire_remote_event(
        &self,
        instance_id: InstanceId,
        player_id: i64,
        arguments: &[asterune_game_protocol::RemoteValue],
    ) -> anyhow::Result<()> {
        self.world.borrow_mut().receive_remote_event(
            instance_id,
            Some(player_id),
            arguments.to_vec(),
        );
        Ok(())
    }

    pub(crate) fn begin_remote_invocation(
        &self,
        _instance_id: InstanceId,
        _player_id: Option<i64>,
        _arguments: &[asterune_game_protocol::RemoteValue],
    ) -> u64 {
        0
    }

    pub(crate) fn complete_remote_invocation(
        &self,
        _call_id: u64,
        _result: Result<Vec<asterune_game_protocol::RemoteValue>, String>,
    ) {
    }

    pub(crate) fn fire_clicked(
        &self,
        instance_id: InstanceId,
        player_id: i64,
    ) -> anyhow::Result<()> {
        self.world.borrow_mut().record_click(instance_id, player_id);
        Ok(())
    }

    pub(crate) fn set_click_hover(&self, player_id: i64, object: Option<InstanceId>) {
        self.world.borrow_mut().set_click_hover(player_id, object);
    }
}
