use super::{Handle, Object, WorldEdit, WorldError, WorldRead};
use crate::instance::{InstanceComponent, InstanceId, PlayerComponent};
use crate::world::World;

#[derive(Clone, Copy)]
pub struct PlayerRef<'w> {
    player: &'w PlayerComponent,
    player_id: i64,
    world: &'w World,
}

fn left() -> WorldError {
    WorldError::Refused {
        operation: "reach the player",
        reason: "the Player has left".into(),
    }
}

fn player_instance(world: &World, player_id: i64) -> Result<InstanceId, WorldError> {
    world.data_model.player_instance(player_id).ok_or_else(left)
}

impl<'w> PlayerRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, player_id: i64) -> Result<Self, WorldError> {
        let id = player_instance(world, player_id)?;
        match world.node(id).map(|node| &node.component) {
            Some(InstanceComponent::Player(player)) => Ok(Self {
                player,
                player_id,
                world,
            }),
            _ => Err(left()),
        }
    }

    pub fn display_name(&self) -> String {
        self.player.display_name.clone()
    }

    pub fn user_id(&self) -> i64 {
        self.player_id
    }

    pub fn focus(&self) -> Option<Handle<Object>> {
        self.player
            .focus
            .map(|id| Handle::new(self.world.scene_id(), id))
    }
}

#[asterune_macros::api(class = "Player", family = "player.identity", read = PlayerRef)]
impl PlayerRef<'_> {
    /// Client locale, such as `en-us`.
    #[api(property = "LocaleId", read_only)]
    pub fn locale_id(&self) -> String {
        self.player.locale_id.clone()
    }

    /// True while the client waits for streamed content to resume gameplay.
    #[api(property = "GameplayPaused", read_only)]
    pub fn gameplay_paused(&self) -> bool {
        self.player.gameplay_paused
    }
}

pub struct PlayerMut<'w> {
    world: &'w mut World,
    player_id: i64,
}

impl<'w> PlayerMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, player_id: i64) -> Self {
        Self { world, player_id }
    }

    fn edit(
        &mut self,
        name: &'static str,
        edit: impl FnOnce(&mut PlayerComponent),
    ) -> Result<(), WorldError> {
        let id = player_instance(self.world, self.player_id)?;
        let Some(InstanceComponent::Player(player)) =
            self.world.node_mut(id).map(|node| &mut node.component)
        else {
            return Err(left());
        };
        edit(player);
        self.world.instances_mut().notify_changed(id, name);
        Ok(())
    }
}

#[asterune_macros::api(class = "Player", family = "player.settings", read = PlayerRef)]
impl PlayerMut<'_> {
    /// Name displayed above the character and in player lists.
    #[api(
        property = "DisplayName", get = display_name, replicate, changed,
        reflect = property("DisplayName", Variant::String(String::new()))
    )]
    pub fn set_display_name(&mut self, name: String) -> Result<(), WorldError> {
        self.edit("DisplayName", |player| player.display_name = name)
    }
}

impl WorldRead<'_> {
    pub fn player(&self, player_id: i64) -> Result<PlayerRef<'_>, WorldError> {
        PlayerRef::of(self.world, player_id)
    }
}

impl WorldEdit<'_> {
    pub fn player(&self, player_id: i64) -> Result<PlayerRef<'_>, WorldError> {
        PlayerRef::of(self.world, player_id)
    }

    pub fn player_mut(&mut self, player_id: i64) -> Result<PlayerMut<'_>, WorldError> {
        PlayerRef::of(self.world, player_id)?;
        Ok(PlayerMut::unchecked(self.world, player_id))
    }
}

#[asterune_macros::api(class = "Player", family = "player.controls", read = PlayerRef)]
impl PlayerMut<'_> {
    /// Center for streaming and interest management. Defaults to the viewed object, then the
    /// controlled object.
    #[api(property = "Focus", get = focus, changed)]
    pub fn set_focus(
        &mut self,
        focus: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let focus = match focus {
            Some(focus) => Some(super::handle::resolve(self.world, focus)?),
            None => None,
        };
        self.world.set_focus(self.player_id, focus);
        Ok(())
    }
}

#[asterune_macros::api(class = "Player", family = "player.account", read = PlayerRef)]
impl PlayerRef<'_> {
    /// Persistent user ID across sessions and places.
    #[api(
        property = "UserId", read_only, ty = "number",
        reflect = property("UserId", Variant::Int(0)).read_only()
    )]
    pub fn user_id_member(&self) -> i64 {
        self.player_id
    }

    /// Object assigned by `Player:Control`, if any.
    #[api(property = "Controlled", read_only)]
    pub fn controlled(&self) -> Option<crate::world_api::Handle<crate::world_api::Object>> {
        self.world
            .controlled_by(self.player_id)
            .map(|id| crate::world_api::Handle::new(self.world.scene_id(), id))
    }

    /// Gamepad assigned by `Players:AddLocal` for split screen. The primary player uses the
    /// keyboard, mouse and Gamepad1 and has no device assignment.
    #[api(property = "Device", read_only, ty = "Enum.UserInputType?")]
    pub fn device(&self) -> Option<crate::world_api::InputType> {
        self.world
            .local_player_pad(self.player_id)
            .map(|pad| crate::world_api::InputType(crate::input::gamepad_input_type(pad)))
    }

    /// Local camera for this player. The primary player uses the current camera, split-screen
    /// players have separate cameras and remote players return nil.
    #[api(property = "Camera", read_only)]
    pub fn camera(&self) -> Option<crate::world_api::Handle<crate::world_api::Camera>> {
        self.world
            .player_camera(self.player_id)
            .map(|id| crate::world_api::Handle::new(self.world.scene_id(), id))
    }

    /// Object selected by `Player:View` without transferring control, if any.
    #[api(property = "Viewed", read_only)]
    pub fn viewed(&self) -> Option<crate::world_api::Handle<crate::world_api::Object>> {
        self.world
            .viewed_by(self.player_id)
            .map(|id| crate::world_api::Handle::new(self.world.scene_id(), id))
    }

    /// UI assigned to this player.
    #[api(property = "UI", read_only)]
    pub fn ui(&self) -> Option<crate::world_api::Handle<crate::world_api::PlayerUI>> {
        let id = player_instance(self.world, self.player_id).ok()?;
        self.world
            .instances()
            .find_first_child_of_class(id, crate::instance::ClassId::PlayerUI, false)
            .map(|found| crate::world_api::Handle::new(self.world.scene_id(), found))
    }
}

#[asterune_macros::api(class = "Player", family = "player.queries", read = PlayerRef)]
impl PlayerRef<'_> {
    /// Reports guest status. No platform currently supplies this information.
    #[api(method = "IsGuest", parallel = "ReadParallel")]
    pub fn is_guest(&self) -> Result<bool, WorldError> {
        Ok(false)
    }

    /// Returns the client-supplied join payload or nil. Validate the payload in `Players.Joining`
    /// before use.
    #[api(
        method = "GetJoinPayload",
        returns = "unknown",
        parallel = "ReadParallel"
    )]
    pub fn get_join_payload(
        &self,
    ) -> Result<Option<asterune_game_protocol::RemoteValue>, WorldError> {
        Ok(self.world.join_payload(self.player_id).cloned())
    }

    /// Reports account verification status. No platform currently supplies this information.
    #[api(method = "IsVerified", parallel = "ReadParallel")]
    pub fn is_verified(&self) -> Result<bool, WorldError> {
        Ok(false)
    }

    /// Returns server round-trip time in seconds. Currently returns zero because latency
    /// measurement is unavailable.
    #[api(method = "GetNetworkPing", parallel = "ReadParallel")]
    pub fn network_ping(&self) -> Result<f64, WorldError> {
        Ok(0.0)
    }
}

#[asterune_macros::api(class = "Player", family = "player.actions", read = PlayerRef)]
impl PlayerMut<'_> {
    /// Assigns input, simulation ownership and camera targeting to `object`. Server only. Each
    /// object has one controller. Pass nil to release control.
    #[api(
        method = "Control",
        args = "object",
        arg_types = "Object?",
        parallel = "SerialOnly"
    )]
    pub fn control(
        &mut self,
        object: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let object = match object {
            Some(object) => Some(super::handle::resolve(self.world, object)?),
            None => None,
        };
        self.world
            .control(self.player_id, object)
            .map_err(|reason| WorldError::Refused {
                operation: "Control",
                reason,
            })
    }

    /// Changes the camera target and interest center without transferring control. Pass nil to
    /// follow the controlled object again.
    #[api(
        method = "View",
        args = "object",
        arg_types = "Object?",
        parallel = "SerialOnly"
    )]
    pub fn view(
        &mut self,
        object: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let object = match object {
            Some(object) => Some(super::handle::resolve(self.world, object)?),
            None => None,
        };
        self.world
            .view(self.player_id, object)
            .map_err(|reason| WorldError::Refused {
                operation: "View",
                reason,
            })
    }

    /// Requests an emote such as `wave` or `dance1`. The character animation controller decides
    /// when it can play.
    #[api(
        method = "PlayEmote",
        args = "emote",
        arg_types = "string",
        parallel = "SerialOnly"
    )]
    pub fn play_emote(&mut self, emote: String) -> Result<(), WorldError> {
        self.world.request_emote(self.player_id, &emote);
        Ok(())
    }

    /// Moves a local or split-screen character along `walk_direction`. Set `relative_to_camera`
    /// for camera-relative movement.
    #[api(
        method = "Move", args = "walkDirection, relativeToCamera",
        arg_types = "Vector3, boolean?", parallel = "SerialOnly", reflect = method("Move")
    )]
    pub fn move_character(
        &mut self,
        walk_direction: glam::Vec3,
        relative_to_camera: Option<bool>,
    ) -> Result<(), WorldError> {
        let server = matches!(
            self.world.data_model.context(),
            crate::datamodel::RuntimeContext::Server
        );
        if (server && !self.world.has_local_player())
            || !self.world.local_players().contains(&self.player_id)
        {
            return Err(WorldError::Refused {
                operation: "Move",
                reason: "Player:Move can only control a player on this machine".into(),
            });
        }
        self.world
            .move_local_player(
                self.player_id,
                walk_direction,
                relative_to_camera.unwrap_or(false),
            )
            .map_err(|_| WorldError::Invalid {
                property: "Move",
                reason: "expects a finite Vector3".into(),
            })
    }

    /// Disconnects the player with `message`. Server only.
    #[api(
        method = "Kick", args = "message", arg_types = "string?", parallel = "SerialOnly",
        reflect = method("Kick")
    )]
    pub fn kick(&mut self, message: Option<String>) -> Result<(), WorldError> {
        if matches!(
            self.world.data_model.context(),
            crate::datamodel::RuntimeContext::Client
        ) {
            return Err(WorldError::Refused {
                operation: "Kick",
                reason: "Kick can only be called from the server".into(),
            });
        }
        self.world
            .request_kick(self.player_id, message.unwrap_or_default());
        Ok(())
    }

    /// Returns the player's `PlayerMouse`.
    #[api(method = "GetMouse", returns = "PlayerMouse", parallel = "SerialOnly")]
    pub fn mouse(&mut self) -> Result<crate::world_api::PlayerMouse, WorldError> {
        Ok(crate::world_api::PlayerMouse(crate::world_api::PlayerId(
            self.player_id,
        )))
    }
}

#[asterune_macros::api(class = "Player", family = "player.chat", read = PlayerRef)]
impl PlayerRef<'_> {
    /// Reports a chat message. Public messages have no recipient.
    #[api(
        event = "Chatted", args = "message, recipient", arg_types = "string, Player?",
        reflect = event("Chatted")
    )]
    pub fn chatted(
        event: &crate::world_api::ChatMessage,
    ) -> Option<(String, Option<crate::world_api::PlayerId>)> {
        Some((event.message.clone(), None))
    }
}

super::engine_enum::engine_enum! {
    TeleportState = "TeleportState", crate::enums::TELEPORT_STATES {
        Started = 0,
        InProgress = 1,
        Failed = 2,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JoinData {
    pub source_place_id: Option<i64>,
    pub teleport_data: Option<serde_json::Value>,
    pub server_id: Option<String>,
}

fn no_backend(operation: &'static str, backend: &str) -> WorldError {
    WorldError::Refused {
        operation,
        reason: format!("needs the {backend} backend, which this host has not been given"),
    }
}

#[asterune_macros::api(class = "Player", family = "player.social", read = PlayerRef)]
impl PlayerRef<'_> {
    /// Checks membership in `group_id`. Requires a groups backend.
    #[api(method = "IsInGroup", args = "group_id", parallel = "ReadParallel")]
    pub fn is_in_group(&self, group_id: i64) -> Result<bool, WorldError> {
        let _ = group_id;
        Err(no_backend("IsInGroup", "groups"))
    }

    /// Returns the player's rank in `group_id`. Requires a groups backend.
    #[api(
        method = "GetRankInGroup",
        args = "group_id",
        parallel = "ReadParallel"
    )]
    pub fn rank_in_group(&self, group_id: i64) -> Result<i64, WorldError> {
        let _ = group_id;
        Err(no_backend("GetRankInGroup", "groups"))
    }

    /// Returns the player's role in `group_id`. Requires a groups backend.
    #[api(
        method = "GetRoleInGroup",
        args = "group_id",
        parallel = "ReadParallel"
    )]
    pub fn role_in_group(&self, group_id: i64) -> Result<String, WorldError> {
        let _ = group_id;
        Err(no_backend("GetRoleInGroup", "groups"))
    }

    /// Checks friendship with `user_id`. Requires a social backend.
    #[api(
        method = "IsFriendsWith", args = "user_id", parallel = "ReadParallel",
        reflect = method("IsFriendsWith")
    )]
    pub fn is_friends_with(&self, user_id: i64) -> Result<bool, WorldError> {
        let _ = user_id;
        Err(no_backend("IsFriendsWith", "social"))
    }

    /// Returns information about how the player joined the session.
    #[api(method = "GetJoinData", returns = "table", parallel = "ReadParallel")]
    pub fn join_data(&self) -> Result<crate::world_api::JoinData, WorldError> {
        let places = self.world.places();
        Ok(crate::world_api::JoinData {
            source_place_id: places.origin().map(|place| place.place_id),
            teleport_data: places
                .arrival_data()
                .and_then(|json| serde_json::from_str(json).ok()),
            server_id: Some(self.world.server_id().to_owned()).filter(|id| !id.is_empty()),
        })
    }
}

#[asterune_macros::api(class = "Player", family = "player.notices", read = PlayerRef)]
impl PlayerRef<'_> {
    /// Reports the newly controlled object or nil when control ends.
    #[api(event = "ControlChanged", args = "object", arg_types = "Object?")]
    pub fn control_changed(
        event: &(
            crate::world_api::SceneId,
            crate::world::player_notices::PlayerNotice,
        ),
    ) -> Option<(Option<Handle<crate::world_api::Object>>,)> {
        match event.1.kind {
            crate::world::player_notices::PlayerNoticeKind::ControlChanged { object } => {
                Some((object.map(|id| Handle::new(event.0, id)),))
            }
            _ => None,
        }
    }

    /// Reports the new view target or nil when the camera resumes following the controlled object.
    #[api(event = "ViewChanged", args = "object", arg_types = "Object?")]
    pub fn view_changed(
        event: &(
            crate::world_api::SceneId,
            crate::world::player_notices::PlayerNotice,
        ),
    ) -> Option<(Option<Handle<crate::world_api::Object>>,)> {
        match event.1.kind {
            crate::world::player_notices::PlayerNoticeKind::ViewChanged { object } => {
                Some((object.map(|id| Handle::new(event.0, id)),))
            }
            _ => None,
        }
    }

    /// Fires when `PlayEmote` requests an emote. The animation controller handles playback.
    #[api(event = "EmoteRequested", args = "emote", arg_types = "string")]
    pub fn emote_requested(
        event: &(
            crate::world_api::SceneId,
            crate::world::player_notices::PlayerNotice,
        ),
    ) -> Option<(String,)> {
        match &event.1.kind {
            crate::world::player_notices::PlayerNoticeKind::EmoteRequested { emote } => {
                Some((emote.clone(),))
            }
            _ => None,
        }
    }

    /// Reports inactivity in seconds. The engine does not currently track idle time.
    #[api(event = "Idled", args = "time", arg_types = "number", reflect = event("Idled"))]
    pub fn idled(
        event: &(
            crate::world_api::SceneId,
            crate::world::player_notices::PlayerNotice,
        ),
    ) -> Option<(f64,)> {
        match event.1.kind {
            crate::world::player_notices::PlayerNoticeKind::Idled { seconds } => Some((seconds,)),
            _ => None,
        }
    }

    /// Fires when the player leaves for another place.
    #[api(
        event = "OnTeleport", args = "teleportState, placeId, spawnName",
        arg_types = "EnumItem, number, string", reflect = event("OnTeleport")
    )]
    pub fn on_teleport(
        event: &(
            crate::world_api::SceneId,
            crate::world::player_notices::PlayerNotice,
        ),
    ) -> Option<(crate::world_api::TeleportState, i64, String)> {
        match &event.1.kind {
            crate::world::player_notices::PlayerNoticeKind::Teleport {
                state,
                place_id,
                spawn,
            } => Some((*state, *place_id, spawn.clone())),
            _ => None,
        }
    }
}

impl WorldRead<'_> {
    pub fn player_notices_since(
        &self,
        cursor: u64,
    ) -> (Vec<crate::world::player_notices::PlayerNotice>, u64) {
        let log = self.world.player_notices();
        (log.since(cursor).cloned().collect(), log.end())
    }
}
