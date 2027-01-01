use crate::app::state::EngineState;
use asterune_game_core::world::motion_state;
use asterune_game_protocol::BodyMotion;

impl EngineState {
    pub(super) fn apply_authoritative_motion(&mut self, bodies: Vec<BodyMotion>) {
        let mut world = self.world.borrow_mut();
        for motion in bodies {
            if world.is_predicted_part(motion.body) {
                continue;
            }
            let (pose, velocity, rot_velocity) = motion_state(&motion);
            let owned = world.body_owner(motion.body)
                == Some(asterune_game_core::NetworkOwner::Player(
                    self.local_player_id,
                ));
            if owned
                && motion.network_owner == Some(self.local_player_id)
                && world.body_epoch(motion.body) == Some(motion.epoch)
                && world.body_topology(motion.body) == Some(motion.topology)
            {
                world.apply_body_motion(motion.body, pose, velocity, rot_velocity);
                self.net_sync.owned_physics_sent.remove(&motion.body);
            }
        }
    }

    pub(super) fn apply_physics(&mut self, server_tick: u64, bodies: Vec<BodyMotion>) {
        {
            let settled = self.net_sync.replicated && self.session.join_loaded;
            let mut world = self.world.borrow_mut();
            world.observe_remote_tick(server_tick);
            let local = asterune_game_core::NetworkOwner::Player(self.local_player_id);
            for motion in bodies {
                if world.is_predicted_part(motion.body) {
                    continue;
                }
                let received = self.net_sync.motion_inbox.receive(
                    &mut world,
                    local,
                    settled,
                    server_tick,
                    &motion,
                );
                if received == asterune_game_core::world::Received::TookOwnership {
                    self.net_sync.owned_physics_sent.remove(&motion.body);
                }
            }
        }
    }

    pub(super) fn retry_waiting_motion(&mut self) {
        if self.net_sync.motion_inbox.waiting() == 0 {
            return;
        }
        let settled = self.net_sync.replicated && self.session.join_loaded;
        let local = asterune_game_core::NetworkOwner::Player(self.local_player_id);
        let mut world = self.world.borrow_mut();
        for body in self.net_sync.motion_inbox.retry(&mut world, local, settled) {
            self.net_sync.owned_physics_sent.remove(&body);
        }
    }
}
