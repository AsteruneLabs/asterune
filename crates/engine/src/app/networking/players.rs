use crate::app::state::EngineState;
use asterune_game_protocol::PlayerSnapshot;

impl EngineState {
    pub(super) fn sync_player_replication(&mut self, snapshot: &PlayerSnapshot) -> bool {
        let mut world = self.world.borrow_mut();
        let was_present = world.data_model.player_instance(snapshot.id).is_some();
        let Some(player) = world
            .data_model
            .on_player_join(snapshot.id, &snapshot.username)
        else {
            return false;
        };
        world.apply_replicated_control(snapshot.id, snapshot.controlled, snapshot.viewed);
        if let Some(node) = world.node_mut(player)
            && node.name != snapshot.username
        {
            node.name = snapshot.username.clone();
            world.instances_mut().notify_changed(player, "Name");
        }

        !was_present
    }

    pub(super) fn apply_joined_players(&mut self, players: Vec<PlayerSnapshot>) {
        for snapshot in players {
            if snapshot.id == self.local_player_id {
                self.local_username = snapshot.username.clone();
            }
            self.insert_player(&snapshot);
        }
    }

    pub(super) fn insert_player(&mut self, snapshot: &PlayerSnapshot) {
        let added = self.sync_player_replication(snapshot);
        if added {
            match &self.script {
                Some(script) => script.fire_player_added(snapshot.id),
                None => self.world.borrow_mut().note_player_joined(snapshot.id),
            }
        }
    }
}
