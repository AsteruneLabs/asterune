use asterune::prelude::*;

pub mod actions;
pub mod assets;
mod shared;

#[cfg(asterune_client)]
mod client;

#[cfg(asterune_server)]
mod server;

pub fn install(app: &mut App) -> Result {
    shared::install(app)?;
    #[cfg(asterune_client)]
    client::install(app)?;
    #[cfg(asterune_server)]
    server::install(app)?;
    Ok(())
}

#[cfg(all(test, asterune_server))]
mod tests {
    use asterune::prelude::*;
    use asterune::testing::TestGame;
    use asterune::world_api::FieldValue;

    use crate::server::HILL;
    use crate::shared::{MEMBERSHIP, SCORE};

    fn field(game: &TestGame, player: i64, component: &str, field: &str) -> FieldValue {
        let read = game.read();
        read.component_field(read.player_instance(player).unwrap(), component, field).unwrap()
    }

    #[asterune::test]
    fn players_join_smaller_team(game: &mut TestGame) {
        game.step(1);
        let ada = game.join("Ada");
        game.step(2);
        let bo = game.join("Bo");
        game.step(2);
        let teams = [field(game, ada, MEMBERSHIP, "Team"), field(game, bo, MEMBERSHIP, "Team")];
        assert_eq!(teams, [FieldValue::String("Red".into()), FieldValue::String("Blue".into())]);
        assert_eq!(field(game, ada, SCORE, "Points"), FieldValue::Float(0.0));
    }

    #[asterune::test]
    fn standing_on_hill_scores(game: &mut TestGame) {
        game.step(1);
        let ada = game.join("Ada");
        game.step(10);
        game.world().move_player_to(ada, HILL + Vec3::new(0.0, 0.5, 0.0));
        game.step(130);
        let FieldValue::Float(points) = field(game, ada, SCORE, "Points") else {
            panic!("points are a number");
        };
        assert!(points >= 1.0, "{points} points after two seconds on the hill");
    }
}
