use asterune_game_core::instance::ClassId;
use asterune_game_core::world_api::{WorldEdit, WorldError, WorldRead};

pub const PACKAGE: &str = "@asterune/hud";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    PlayerList,
    Nameplates,
}

impl Piece {
    pub fn attribute(self) -> &'static str {
        match self {
            Self::PlayerList => "PlayerListEnabled",
            Self::Nameplates => "NameplatesEnabled",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::PlayerList => "PlayerList",
            Self::Nameplates => "Nameplates",
        }
    }
}

pub fn set_enabled(scene: &mut WorldEdit, piece: Piece, enabled: bool) -> Result<(), WorldError> {
    use asterune_game_core::reflection::Variant;
    let players = scene.required_service(ClassId::Players)?;
    scene.instance_mut(players)?.set_attribute(
        piece.attribute().to_owned(),
        if enabled {
            Variant::Nil
        } else {
            Variant::Bool(false)
        },
    )
}

pub fn enabled(read: &WorldRead, piece: Piece) -> bool {
    if !read.uses_package(PACKAGE) {
        return false;
    }
    let Ok(players) = read.required_service(ClassId::Players) else {
        return true;
    };
    read.attribute_bool(players, piece.attribute()) != Some(false)
}
