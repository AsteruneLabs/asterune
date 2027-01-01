use crate::world::World;

#[derive(Clone, Copy)]
pub struct DataModelRef<'w> {
    world: &'w World,
}

impl<'w> DataModelRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World) -> Self {
        Self { world }
    }
}

#[asterune_macros::api(class = "DataModel", family = "data_model.identity", read = crate::world_api::DataModelRef)]
impl DataModelRef<'_> {
    /// The place being played.
    #[api(property = "PlaceId", read_only, ty = "number")]
    pub fn place_id(&self) -> i64 {
        self.world.places().place_id()
    }

    /// This server's session ID.
    #[api(property = "ServerId", read_only)]
    pub fn server_id(&self) -> String {
        self.world.server_id().to_owned()
    }

    /// The game the place belongs to.
    #[api(property = "GameId", read_only, ty = "number")]
    pub fn game_id(&self) -> i64 {
        self.world.game_identity().game_id
    }

    /// The place's published version.
    #[api(property = "PlaceVersion", read_only, ty = "number")]
    pub fn place_version(&self) -> i64 {
        i64::from(self.world.game_identity().place_version)
    }

    /// The private server this session is, if it is one.
    #[api(property = "PrivateServerId", read_only)]
    pub fn private_server_id(&self) -> String {
        self.world.game_identity().private_server_id.clone()
    }

    /// Who owns the private server this session is.
    #[api(property = "PrivateServerOwnerId", read_only, ty = "number")]
    pub fn private_server_owner_id(&self) -> i64 {
        self.world.game_identity().private_server_owner_id
    }
}
