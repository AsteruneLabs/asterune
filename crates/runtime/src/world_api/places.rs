use super::{Handle, ScreenGui, WorldEdit, WorldError, WorldRead};
use crate::datamodel::RuntimeContext;
use crate::places::Departure;
pub use crate::places::PlaceMove;
pub use crate::session::PlaceDescriptor;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrival {
    pub origin: Option<PlaceDescriptor>,
    pub data: Option<serde_json::Value>,
    pub spawn: Option<String>,
}

fn refused(operation: &'static str, reason: String) -> WorldError {
    WorldError::Refused { operation, reason }
}

fn encode(data: Option<serde_json::Value>) -> Option<String> {
    data.map(|value| value.to_string())
}

impl WorldRead<'_> {
    pub fn places(&self) -> &[PlaceDescriptor] {
        self.world.places().all()
    }

    pub fn current_place(&self) -> PlaceDescriptor {
        self.world.places().current()
    }

    pub fn find_place(&self, key: &str) -> Option<&PlaceDescriptor> {
        self.world.places().find(key)
    }

    pub fn places_tagged<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a PlaceDescriptor> {
        self.world.places().tagged(tag)
    }

    pub fn arrival(&self) -> Arrival {
        let places = self.world.places();
        Arrival {
            origin: places.origin().cloned(),
            data: places
                .arrival_data()
                .and_then(|json| serde_json::from_str(json).ok()),
            spawn: places.arrival_spawn().map(str::to_owned),
        }
    }

    pub fn session_code(&self) -> Option<&str> {
        self.world.places().session()
    }

    pub fn project_id(&self) -> &str {
        self.world.places().project_id()
    }

    pub fn place_id(&self) -> i64 {
        self.world.places().place_id()
    }

    pub fn arriving_loading_screen(&self) -> Option<Handle<ScreenGui>> {
        let id = self.world.places().arriving_screen()?;
        self.handle::<ScreenGui>(id).ok()
    }

    pub fn place_departures_since(&self, cursor: u64) -> (Vec<Departure>, u64) {
        let log = self.world.places().departures();
        (log.since(cursor).cloned().collect(), log.end())
    }
}

impl WorldEdit<'_> {
    pub fn go_to_place(
        &mut self,
        key: &str,
        data: Option<serde_json::Value>,
        options: PlaceMove,
    ) -> Result<bool, WorldError> {
        let destination = self
            .world
            .places()
            .resolve(key)
            .map_err(|reason| refused("go to a place", reason))?;
        let spawn = options.spawn.clone().unwrap_or_default();
        let departed = self
            .world
            .places_mut()
            .depart(&destination, encode(data), options)
            .map_err(|reason| refused("go to a place", reason))?;
        if departed && let Some(player) = self.world.local_player_id() {
            self.note_teleport(&[player], destination.place_id, spawn);
        }
        Ok(departed)
    }

    fn note_teleport(&mut self, players: &[i64], place_id: i64, spawn: String) {
        for &player in players {
            self.world.note_player(
                player,
                crate::world::player_notices::PlayerNoticeKind::Teleport {
                    state: super::TeleportState::Started,
                    place_id,
                    spawn: spawn.clone(),
                },
            );
        }
    }

    pub fn go_back(
        &mut self,
        data: Option<serde_json::Value>,
        options: PlaceMove,
    ) -> Result<bool, WorldError> {
        let Some(key) = self.world.places().origin_key().map(str::to_owned) else {
            return Ok(false);
        };
        self.go_to_place(&key, data, options)
    }

    pub fn send_to_place(
        &mut self,
        players: &[i64],
        key: &str,
        data: Option<serde_json::Value>,
        options: PlaceMove,
    ) -> Result<(), WorldError> {
        if self.world.data_model.context() != RuntimeContext::Server {
            return Err(refused(
                "send players to a place",
                "a server's call: the server decides who goes where".to_owned(),
            ));
        }
        let mut ids: Vec<i64> = Vec::new();
        for &id in players {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let destination = self
            .world
            .places()
            .resolve(key)
            .map_err(|reason| refused("send players to a place", reason))?;
        let present: Vec<i64> = self
            .world
            .data_model
            .player_records()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let spawn = options.spawn.clone().unwrap_or_default();
        self.world
            .places_mut()
            .send(ids.clone(), &present, &destination, encode(data), options)
            .map_err(|reason| refused("send players to a place", reason))?;
        self.note_teleport(&ids, destination.place_id, spawn);
        Ok(())
    }

    pub fn set_loading_screen(
        &mut self,
        screen: Option<Handle<ScreenGui>>,
    ) -> Result<(), WorldError> {
        let id = match screen {
            Some(screen) => Some(self.read().resolve(screen)?),
            None => None,
        };
        self.world.places_mut().set_departing_screen(id);
        Ok(())
    }
}
