use asterune::prelude::*;
use asterune::world_api::{ComponentDef, FieldDef};

pub const MEMBERSHIP: &str = "Membership";
pub const SCORE: &str = "Score";

pub fn install(app: &mut App) -> Result {
    app.define_component(ComponentDef::new(MEMBERSHIP).field(FieldDef::string("Team", "")).on(["Player"]));
    app.define_component(ComponentDef::new(SCORE).field(FieldDef::number("Points", 0.0)).on(["Player"]));
    Ok(())
}
