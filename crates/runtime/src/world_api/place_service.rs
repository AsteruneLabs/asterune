use super::{PlaceDescriptor, WorldError};
use crate::instance::{ClassId, InstanceId};
use crate::world::World;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceTarget(pub String);

#[derive(Clone, Debug, PartialEq)]
pub struct PlaceSession {
    pub code: Option<String>,
    pub place: PlaceDescriptor,
}

#[derive(Clone, Copy)]
pub struct ScenesRef<'w> {
    world: &'w World,
}

impl<'w> ScenesRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) if node.class == ClassId::Scenes => Ok(Self { world }),
            _ => Err(super::component_view::wrong(world, id, "Scenes")),
        }
    }
}

pub struct ScenesMut<'w> {
    world: &'w mut World,
}

impl<'w> ScenesMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, _id: InstanceId) -> Self {
        Self { world }
    }
}

#[asterune_macros::api(class = "Scenes", family = "place_service.listing", read = ScenesRef)]
impl ScenesRef<'_> {
    /// The project this game belongs to.
    #[api(property = "ProjectId", read_only)]
    pub fn project_id(&self) -> String {
        self.world.places().project_id().to_owned()
    }

    /// This place.
    #[api(
        property = "Current", read_only, ty = "Scene",
        reflect = property("Current", Variant::Nil).read_only()
    )]
    pub fn current(&self) -> crate::world_api::PlaceDescriptor {
        self.world.places().current()
    }

    /// Every place of the game.
    #[api(
        property = "All", read_only, ty = "{ Scene }",
        reflect = property("All", Variant::Nil).read_only()
    )]
    pub fn all(&self) -> Vec<crate::world_api::PlaceDescriptor> {
        self.world.places().all().to_vec()
    }

    /// What the place the players left sent with them.
    #[api(
        property = "Arrival", read_only, ty = "any",
        reflect = property("Arrival", Variant::Nil).read_only()
    )]
    pub fn arrival(&self) -> Option<serde_json::Value> {
        self.world
            .places()
            .arrival_data()
            .and_then(|json| serde_json::from_str(json).ok())
    }

    /// The place they came from, when it is one of this game's.
    #[api(
        property = "Origin", read_only, ty = "Scene?",
        reflect = property("Origin", Variant::Nil).read_only()
    )]
    pub fn origin(&self) -> Option<crate::world_api::PlaceDescriptor> {
        self.world.places().origin().cloned()
    }

    /// The Object they were sent to stand on, by name.
    #[api(
        property = "Spawn", read_only, ty = "string?",
        reflect = property("Spawn", Variant::Nil).read_only()
    )]
    pub fn spawn(&self) -> Option<String> {
        self.world.places().arrival_spawn().map(str::to_owned)
    }

    /// This session (private when it has a code).
    #[api(
        property = "Session", read_only, ty = "PlaceSession",
        reflect = property("Session", Variant::Nil).read_only()
    )]
    pub fn session(&self) -> crate::world_api::PlaceSession {
        crate::world_api::PlaceSession {
            code: self.world.places().session().map(str::to_owned),
            place: self.world.places().current(),
        }
    }

    /// The loading screen the place they left carried into this one.
    #[api(property = "LoadingScreen", read_only, ty = "ScreenGui?")]
    pub fn loading_screen(&self) -> Option<crate::world_api::Handle<crate::world_api::Instance>> {
        let id = self.world.places().arriving_screen()?;
        self.world.node(id)?;
        Some(crate::world_api::Handle::new(self.world.scene_id(), id))
    }

    /// The place `key`, if the game has it.
    #[api(
        method = "Find", args = "key", returns = "Scene?", parallel = "ReadParallel",
        reflect = method("Find")
    )]
    pub fn find(
        &self,
        key: String,
    ) -> Result<Option<crate::world_api::PlaceDescriptor>, WorldError> {
        Ok(self.world.scene_descriptor(&key))
    }

    /// The places carrying `tag`.
    #[api(
        method = "Tagged", args = "tag", returns = "{ Scene }", parallel = "ReadParallel",
        reflect = method("Tagged")
    )]
    pub fn tagged(
        &self,
        tag: String,
    ) -> Result<Vec<crate::world_api::PlaceDescriptor>, WorldError> {
        Ok(self.world.places().tagged(&tag).cloned().collect())
    }
}

#[asterune_macros::api(class = "Scenes", family = "place_service.moves", read = ScenesRef)]
impl ScenesMut<'_> {
    /// Moves everyone on this peer to `destination`, sending `data` with
    /// them; false when they are already there.
    #[api(
        method = "Go", args = "destination, data, options",
        arg_types = "string | number | Scene, any?, MoveOptions?", returns = "boolean",
        parallel = "SerialOnly", reflect = method("Go")
    )]
    pub fn go(
        &mut self,
        destination: crate::world_api::PlaceTarget,
        data: Option<serde_json::Value>,
        options: Option<crate::world_api::PlaceMove>,
    ) -> Result<bool, WorldError> {
        crate::world_api::WorldEdit::new(self.world).go_to_place(
            &destination.0,
            data,
            options.unwrap_or_default(),
        )
    }

    /// Moves everyone back to the place they came from; false when there is
    /// none.
    #[api(
        method = "Back", args = "data, options", arg_types = "any?, MoveOptions?",
        returns = "boolean", parallel = "SerialOnly", reflect = method("Back")
    )]
    pub fn back(
        &mut self,
        data: Option<serde_json::Value>,
        options: Option<crate::world_api::PlaceMove>,
    ) -> Result<bool, WorldError> {
        crate::world_api::WorldEdit::new(self.world).go_back(data, options.unwrap_or_default())
    }

    /// Sends `players` to `destination` (a server's call).
    #[api(
        method = "Send", args = "players, destination, data, options",
        arg_types = "Player | { Player }, string | number | Scene, any?, MoveOptions?",
        parallel = "SerialOnly", reflect = method("Send").server_only()
    )]
    pub fn send(
        &mut self,
        players: Vec<crate::world_api::PlayerId>,
        destination: crate::world_api::PlaceTarget,
        data: Option<serde_json::Value>,
        options: Option<crate::world_api::PlaceMove>,
    ) -> Result<(), WorldError> {
        let ids: Vec<i64> = players.iter().map(|player| player.0).collect();
        crate::world_api::WorldEdit::new(self.world).send_to_place(
            &ids,
            &destination.0,
            data,
            options.unwrap_or_default(),
        )
    }

    /// The crate::world_api::ScreenGui to carry into the next place (none to carry nothing).
    #[api(
        method = "SetLoadingScreen",
        args = "gui",
        arg_types = "ScreenGui?",
        parallel = "SerialOnly"
    )]
    pub fn set_loading_screen(
        &mut self,
        gui: Option<crate::world_api::Handle<crate::world_api::ScreenGui>>,
    ) -> Result<(), WorldError> {
        crate::world_api::WorldEdit::new(self.world).set_loading_screen(gui)
    }

    /// The players are leaving for `destination`.
    #[api(
        event = "Leaving", args = "destination", arg_types = "Scene",
        reflect = event("Leaving")
    )]
    pub fn leaving(
        departure: &crate::places::Departure,
    ) -> Option<(crate::world_api::PlaceDescriptor,)> {
        Some((departure.place.clone(),))
    }
}
