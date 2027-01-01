use asterune_game_core::world::instance_replica::InstanceBatch;
use asterune_game_protocol::{PlaceDelivery, ReplicaUpdate};

const MAX_PLACE_BYTES: usize = 128 * 1024 * 1024;

pub(super) enum Update {
    Predicted(u64, asterune_game_protocol::ObjectState),
    Impulses(Vec<asterune_game_protocol::BodyImpulse>),
    Simulation(asterune_game_protocol::SimulationSettings),
    Physics(u64, Vec<asterune_game_protocol::BodyMotion>),
    AuthoritativeMotion(Vec<asterune_game_protocol::BodyMotion>),
    Components(ReplicaUpdate),
    Instances(InstanceBatch),
    Terrain(Vec<u8>),
    Water(Vec<(u64, Vec<u8>)>),
    Replicated,
    Entities(Vec<u8>),
    Animation(Vec<asterune_game_protocol::GraphUpdate>),
    Scene(asterune_game_protocol::SceneSnapshot),
}

#[derive(Debug)]
pub(super) struct PlaceContentChunk {
    pub(super) place_id: i64,
    pub(super) place_key: String,
    pub(super) delivery: u32,
    pub(super) chunk_index: u16,
    pub(super) chunk_count: u16,
    pub(super) arrival_data: Option<String>,
    pub(super) arrival_spawn: Option<String>,
    pub(super) from_place: Option<String>,
    pub(super) session: Option<String>,
    pub(super) places: Vec<asterune_game_protocol::PlaceDescriptorSnapshot>,
    pub(super) content_ids: Vec<u64>,
    pub(super) bytes: Vec<u8>,
    pub(super) packages: Option<Vec<String>>,
    pub(super) natives_left_out: Vec<String>,
}

#[derive(Debug)]
pub(super) struct CompletedPlace {
    pub(super) delivery: PlaceDelivery,
    pub(super) content: PlaceContentChunk,
}

struct Transfer {
    delivery: PlaceDelivery,
    content: PlaceContentChunk,
    next_chunk: u16,
}

#[derive(Default)]
pub(in crate::app) struct Staging {
    entered: Option<PlaceDelivery>,
    incoming: Option<Transfer>,
    pending: Vec<(PlaceDelivery, Update)>,
}

impl Staging {
    pub(in crate::app) fn current(&self) -> u32 {
        self.entered.map_or(0, PlaceDelivery::to_wire)
    }

    pub(super) fn receive(&mut self, delivery: u32, update: Update) -> Option<Update> {
        let Some(delivery) = PlaceDelivery::from_wire(delivery) else {
            return Some(update);
        };
        if self.entered == Some(delivery) {
            return Some(update);
        }
        if self
            .entered
            .is_some_and(|entered| !delivery.is_after(entered))
            || self.incoming.as_ref().is_some_and(|incoming| {
                delivery != incoming.delivery && !delivery.is_after(incoming.delivery)
            })
        {
            return None;
        }
        self.pending.push((delivery, update));
        None
    }

    pub(super) fn enter(&mut self, delivery: PlaceDelivery) -> Vec<Update> {
        debug_assert!(
            self.entered
                .is_none_or(|entered| delivery.is_after(entered))
        );
        self.entered = Some(delivery);
        let mut ready = Vec::new();
        let mut future = Vec::new();
        for (held, update) in std::mem::take(&mut self.pending) {
            if held == delivery {
                ready.push(update);
            } else if held.is_after(delivery) {
                future.push((held, update));
            }
        }
        self.pending = future;
        ready
    }

    pub(super) fn push_place(
        &mut self,
        chunk: PlaceContentChunk,
    ) -> Result<Option<CompletedPlace>, &'static str> {
        let result = self.assemble(chunk);
        if result.is_err() {
            *self = Self::default();
        }
        result
    }

    fn assemble(
        &mut self,
        chunk: PlaceContentChunk,
    ) -> Result<Option<CompletedPlace>, &'static str> {
        let Some(delivery) = PlaceDelivery::from_wire(chunk.delivery) else {
            return Err("the server's place has no delivery identity");
        };
        if self
            .entered
            .is_some_and(|entered| !delivery.is_after(entered))
            || self.incoming.as_ref().is_some_and(|incoming| {
                delivery != incoming.delivery && !delivery.is_after(incoming.delivery)
            })
        {
            return Ok(None);
        }
        if chunk.chunk_count == 0 || chunk.chunk_index >= chunk.chunk_count {
            return Err("the server's place has an invalid chunk range");
        }
        if chunk.chunk_index == 0 {
            if self
                .incoming
                .as_ref()
                .is_some_and(|incoming| incoming.delivery == delivery)
            {
                return Err("the server's place restarted before its last chunk");
            }
            if chunk.bytes.len() > MAX_PLACE_BYTES {
                return Err("the server's place is larger than a place can be");
            }
            self.pending
                .retain(|(held, _)| *held == delivery || held.is_after(delivery));
            self.incoming = Some(Transfer {
                delivery,
                content: chunk,
                next_chunk: 1,
            });
        } else {
            let Some(incoming) = self.incoming.as_mut() else {
                return Err("the server's place arrived without its first chunk");
            };
            if incoming.delivery != delivery
                || incoming.content.place_id != chunk.place_id
                || incoming.content.place_key != chunk.place_key
                || incoming.next_chunk != chunk.chunk_index
                || incoming.content.chunk_count != chunk.chunk_count
            {
                return Err("the server's place chunks do not describe one ordered transfer");
            }
            if chunk.bytes.len() > MAX_PLACE_BYTES - incoming.content.bytes.len() {
                return Err("the server's place is larger than a place can be");
            }
            incoming.content.bytes.extend_from_slice(&chunk.bytes);
            incoming.next_chunk += 1;
        }
        if self
            .incoming
            .as_ref()
            .is_some_and(|incoming| incoming.next_chunk == incoming.content.chunk_count)
        {
            let incoming = self.incoming.take().expect("completed transfer");
            Ok(Some(CompletedPlace {
                delivery: incoming.delivery,
                content: incoming.content,
            }))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests;
