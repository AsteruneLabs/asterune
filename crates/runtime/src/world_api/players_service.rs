use super::{WorldEdit, WorldError, WorldRead};
use crate::instance::PlayersServiceComponent;
use crate::world::World;

#[derive(Clone)]
pub struct PlayersRef {
    players: PlayersServiceComponent,
}

impl PlayersRef {
    #[doc(hidden)]
    pub fn of(world: &World) -> Self {
        Self {
            players: world.data_model.players_settings(),
        }
    }

    pub fn max_players(&self) -> u32 {
        self.players.max_players
    }
}

impl WorldRead<'_> {
    pub fn players_service(&self) -> PlayersRef {
        PlayersRef::of(self.world)
    }
}

impl WorldEdit<'_> {
    pub fn players_service(&self) -> PlayersRef {
        PlayersRef::of(self.world)
    }
}

#[derive(Clone, Copy)]
pub struct RosterRef<'w> {
    world: &'w World,
}

impl<'w> RosterRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World) -> Self {
        Self { world }
    }

    pub fn num_players(&self) -> u32 {
        self.world.data_model.player_records().len() as u32
    }

    pub fn local_player(&self) -> Option<super::PlayerId> {
        if !matches!(
            self.world.data_model.context(),
            crate::datamodel::RuntimeContext::Client
        ) {
            return None;
        }
        let id = self.world.local_player_id()?;
        self.world
            .data_model
            .player_instance(id)
            .is_some()
            .then_some(super::PlayerId(id))
    }
}

pub struct RosterMut<'w> {
    world: &'w mut World,
    client: bool,
}

impl<'w> RosterMut<'w> {
    #[doc(hidden)]
    pub fn for_caller(world: &'w mut World, client: bool) -> Self {
        Self { world, client }
    }
}

#[asterune_macros::api(class = "Players", family = "players.roster", read = RosterRef)]
impl RosterRef<'_> {
    /// How many players are here.
    #[api(property = "NumPlayers", read_only, ty = "number")]
    pub fn num_players_member(&self) -> u32 {
        self.num_players()
    }

    /// This client's player (nil on a server).
    #[api(
        property = "LocalPlayer", read_only, ty = "Player",
        reflect = property("LocalPlayer", Variant::Instance(None)).read_only()
    )]
    pub fn local_player_member(&self) -> Option<crate::world_api::PlayerId> {
        self.local_player()
    }

    /// Every player here, in the order they joined.
    #[api(method = "GetPlayers", returns = "table", parallel = "ReadParallel", reflect = method("GetPlayers"))]
    pub fn players(&self) -> Result<Vec<crate::world_api::PlayerId>, WorldError> {
        Ok(self
            .world
            .data_model
            .player_records()
            .into_iter()
            .map(|(id, _)| crate::world_api::PlayerId(id))
            .collect())
    }

    /// The player with user ID `userId`, if they are here.
    #[api(
        method = "GetPlayerByUserId", args = "userId", returns = "Player?",
        parallel = "ReadParallel", reflect = method("GetPlayerByUserId")
    )]
    pub fn player_by_user_id(
        &self,
        user_id: i64,
    ) -> Result<Option<crate::world_api::PlayerId>, WorldError> {
        Ok(self
            .world
            .data_model
            .player_instance(user_id)
            .map(|_| crate::world_api::PlayerId(user_id)))
    }

    /// The player whose body `instance` is or is in (what they control: a
    /// touched limb's player), if anyone's.
    #[api(
        method = "GetPlayerFromBody", arg_types = "Instance", returns = "Player?",
        parallel = "ReadParallel", reflect = method("GetPlayerFromBody")
    )]
    pub fn player_from_body(
        &self,
        instance: Option<crate::world_api::Handle<crate::world_api::Instance>>,
    ) -> Result<Option<crate::world_api::PlayerId>, WorldError> {
        Ok(instance
            .and_then(|instance| self.world.player_of_body(instance.id()))
            .map(crate::world_api::PlayerId))
    }
}

#[asterune_macros::api(class = "Players", family = "players.actions", read = RosterRef)]
impl RosterMut<'_> {
    /// Says `message` as the local player in offline play.
    #[api(method = "Chat", parallel = "SerialOnly", reflect = method("Chat"))]
    pub fn chat(&mut self, message: String) -> Result<(), WorldError> {
        self.client_only("Players:Chat is client-only")?;
        self.world.request_chat(&crate::world::chat_text(&message))
    }

    /// Makes a player `userId` named `name` with a character at the spawn
    /// (a solo game's own player).
    #[api(
        method = "CreateLocalPlayer",
        args = "userId, name",
        returns = "Player",
        parallel = "SerialOnly"
    )]
    pub fn create_local_player(
        &mut self,
        user_id: i64,
        name: String,
    ) -> Result<crate::world_api::PlayerId, WorldError> {
        self.world.add_player(user_id, &name);
        Ok(crate::world_api::PlayerId(user_id))
    }
}

impl RosterMut<'_> {
    fn client_only(&self, reason: &'static str) -> Result<(), WorldError> {
        if self.client {
            Ok(())
        } else {
            Err(WorldError::Refused {
                operation: "chat",
                reason: reason.into(),
            })
        }
    }
}

#[asterune_macros::api(class = "Players", family = "players.signals", read = RosterRef)]
impl RosterRef<'_> {
    /// Fires as a player joins, before `PlayerAdded`: the moment to read
    /// what their client offered (`player:GetJoinPayload()`) and check it.
    #[api(event = "Joining", args = "player", arg_types = "Player")]
    pub fn joining(event: &crate::world_api::PlayerEvent) -> Option<(crate::world_api::PlayerId,)> {
        event
            .joining
            .then_some((crate::world_api::PlayerId(event.player_id),))
    }

    /// Fires when a player joins.
    #[api(event = "PlayerAdded", args = "player", arg_types = "Player", reflect = event("PlayerAdded"))]
    pub fn player_added(
        event: &crate::world_api::PlayerEvent,
    ) -> Option<(crate::world_api::PlayerId,)> {
        (event.joined && !event.joining).then_some((crate::world_api::PlayerId(event.player_id),))
    }

    /// Fires when a player is leaving (they can still be read).
    #[api(
        event = "PlayerRemoving", args = "player", arg_types = "Player",
        reflect = event("PlayerRemoving")
    )]
    pub fn player_removing(
        event: &crate::world_api::PlayerEvent,
    ) -> Option<(crate::world_api::PlayerId,)> {
        (!event.joined).then_some((crate::world_api::PlayerId(event.player_id),))
    }
}
