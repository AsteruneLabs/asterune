use asterune::prelude::*;
use asterune::world_api::FieldValue;

use crate::shared::{MEMBERSHIP, SCORE};

pub(crate) const HILL: Vec3 = Vec3::new(0.0, 0.5, 14.0);
const HILL_REACH: f32 = 5.0;

#[asterune::state]
#[derive(Default)]
struct Clock {
    since: f32,
}

pub fn install(app: &mut App) -> Result {
    app.insert_state(Clock::default());
    app.add_startup_systems(build)?;
    app.add_systems(Stage::Events, join)?;
    app.add_systems(Stage::Update, score)?;
    Ok(())
}

fn build(mut scene: WorldEdit) -> Result {
    let world = scene.world_root();
    let ground = Object::block().named("Ground").size(Vec3::new(80.0, 1.0, 80.0)).at(Vec3::new(0.0, -0.5, 0.0));
    scene.spawn(ground.color(Color::from_rgb(70, 90, 70)).anchored(), world)?;
    let hill = Object::block().named("Hill").size(Vec3::new(HILL_REACH * 2.0, 1.0, HILL_REACH * 2.0)).at(HILL);
    scene.spawn(hill.color(Color::from_rgb(240, 200, 90)).anchored(), world)?;
    info!("the hill is ready");
    Ok(())
}

fn team(read: &WorldRead, player: i64) -> Option<String> {
    match read.component_field(read.player_instance(player)?, MEMBERSHIP, "Team").ok()? {
        FieldValue::String(team) => Some(team),
        _ => None,
    }
}

fn join(joins: Events<PlayerEvent>, mut scene: WorldEdit) -> Result {
    for joined in joins.iter().filter(|event| event.joined) {
        let reds = scene.read().players().into_iter().filter(|p| team(&scene.read(), *p).as_deref() == Some("Red")).count();
        let blues = scene.read().players().into_iter().filter(|p| team(&scene.read(), *p).as_deref() == Some("Blue")).count();
        let side = if reds <= blues { "Red" } else { "Blue" };
        let Some(player) = scene.read().player_instance(joined.player_id) else { continue };
        let name = scene.read().instance(player)?.name();
        info!("{name} joined {side}");
        scene.add_component(player, MEMBERSHIP, &[("Team", FieldValue::String(side.into()))])?;
        scene.add_component(player, SCORE, &[])?;
    }
    Ok(())
}

fn score(time: Res<Time>, mut clock: ResMut<Clock>, mut scene: WorldEdit) -> Result {
    clock.since += time.dt();
    if clock.since < 1.0 {
        return Ok(());
    }
    clock.since -= 1.0;
    for id in scene.read().players() {
        let read = scene.read();
        let (Some(player), Some(body)) = (read.player_instance(id), read.body(id)) else { continue };
        let at = read.object(body)?.position() - HILL;
        let Ok(FieldValue::Float(points)) = read.component_field(player, SCORE, "Points") else { continue };
        if at.x.abs() <= HILL_REACH && at.z.abs() <= HILL_REACH {
            scene.set_component_field(player, SCORE, "Points", FieldValue::Float(points + 1.0))?;
        }
    }
    Ok(())
}
