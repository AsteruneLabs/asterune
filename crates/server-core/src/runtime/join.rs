use std::collections::HashMap;

use asterune_game_core::World;
use asterune_game_protocol::replication::SharedStringDictionary;
use asterune_game_protocol::{
    PlayerSnapshot, RemoteAncestor, RemoteEndpointSnapshot, SceneSnapshot, ServerMessage,
};

use crate::runtime::remotes::{RemoteEndpointState, remote_ancestor_chain, remote_endpoint_state};
use crate::runtime::types::Runtime;

pub(super) struct JoinView {
    pub(super) gravity: f32,
    pub(super) scene: SceneSnapshot,
    remotes: HashMap<u64, RemoteEndpointState>,
    remote_ancestors: HashMap<u64, Vec<(u64, String, u64)>>,
}

impl JoinView {
    pub(super) fn of(world: &World) -> Self {
        let remotes = remote_endpoint_state(world);
        let remote_ancestors = remotes
            .keys()
            .map(|&id| (id, remote_ancestor_chain(world, id)))
            .collect();
        Self {
            gravity: world.gravity,
            scene: world.scene_snapshot(),
            remotes,
            remote_ancestors,
        }
    }

    pub(super) fn remote_endpoints(
        &self,
        strings: &mut SharedStringDictionary,
    ) -> Vec<RemoteEndpointSnapshot> {
        self.remotes
            .iter()
            .map(|(&id, remote)| RemoteEndpointSnapshot {
                id,
                class: remote.class,
                name: strings.encode(&remote.name),
                parent: remote.parent,
                qos: remote.qos,
                ancestors: self
                    .remote_ancestors
                    .get(&id)
                    .map(|chain| {
                        chain
                            .iter()
                            .map(|(id, name, parent)| RemoteAncestor {
                                id: *id,
                                name: strings.encode(name),
                                parent: *parent,
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect()
    }
}

impl Runtime {
    pub(super) fn send_join_pages(
        &mut self,
        session: u64,
        view: &JoinView,
        remotes: Vec<RemoteEndpointSnapshot>,
        players: Vec<PlayerSnapshot>,
    ) {
        self.reliable(
            session,
            ServerMessage::JoinDataPage {
                join_id: session,
                page_index: 0,
                page_count: 1,
                gravity: Some(view.gravity),
                remotes,
                players,
            },
        );
    }
}
