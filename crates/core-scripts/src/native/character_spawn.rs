use std::collections::BTreeMap;

use asterune_game_core::native::{App, CoreScript, ResMut, Result, Role, Stage, WorldEdit};
use asterune_game_core::reflection::Variant;
use asterune_game_core::scene::live::SceneEventKind;
use asterune_game_core::world_api::{
    ComponentDef, FieldDef, FieldValue, Handle, Instance, Object, Transform, Trigger, Vec3,
    WalkMode, WorldError, WorldRead,
};

pub const SCRIPT: CoreScript = CoreScript {
    id: "character/Spawn",
    package: Some("@asterune/character"),
    parent: None,
    roles: &[Role::Server],
    install,
    source: include_str!("character_spawn.rs"),
};

pub const ASTRA_TWIN: &str =
    include_str!("../../../../engine/packages/asterune/character/Server/Spawn.server.astra");

pub const BODY_SCENE: &str = "@asterune/character:Body";
pub const BODY_ATTRIBUTE: &str = "CharacterOf";

pub const SPAWN_POINT: &str = "SpawnPoint";
pub const KILL_VOLUME: &str = "KillVolume";

pub const FIRST_PERSON_BODY: &str = "FirstPersonBody";

pub fn components() -> [ComponentDef; 3] {
    [
        ComponentDef::new(FIRST_PERSON_BODY)
            .field(
                FieldDef::boolean("Visible", false)
                    .doc("Whether players see their own body in first person, from the neck down"),
            )
            .field(FieldDef::boolean("Arms", true).doc(
                "Whether its arms are seen and cast a shadow. Off for a game that draws arms of \
                 its own",
            ))
            .field(FieldDef::boolean("Shadow", true).doc("Whether the body casts its shadow"))
            .field(
                FieldDef::number("SetBack", 0.16)
                    .min(0.0)
                    .max(0.5)
                    .doc("Metres a visible body's neck stays behind the camera"),
            )
            .on(["Object"])
            .doc(
                "What players see of their own body in first person. Goes on the camera's rig, \
                 the Object named CharacterCamera",
            ),
        ComponentDef::new(SPAWN_POINT)
            .field(FieldDef::boolean("Enabled", true).doc("Whether bodies start here"))
            .field(FieldDef::number("WalkSpeed", 0.0).min(0.0).doc(
                "How fast bodies that start here walk, in metres a second. 0: as fast as the \
                 body scene says",
            ))
            .on(["Object"])
            .doc("Players' bodies start on top of this Object, facing its front"),
        ComponentDef::new(KILL_VOLUME)
            .field(FieldDef::boolean("Enabled", true).doc("Whether it destroys what is in it"))
            .on(["Object"])
            .doc(
                "Destroys what comes into its Object's Trigger. A player whose body it takes \
                 starts again on a SpawnPoint",
            ),
    ]
}

pub fn install(app: &mut App) -> Result {
    for component in components() {
        app.define_component(component);
    }
    app.insert_snapshot_resource("core.Spawn", Spawner::default());
    app.add_system("core.Spawn", Stage::Events, spawn)?;
    Ok(())
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Spawner {
    bodies: BTreeMap<i64, Handle<Object>>,
    paced: Vec<(Handle<Object>, f32)>,
    scene_cursor: u64,
}

impl Spawner {
    fn pace(&mut self, scene: &mut WorldEdit, body: Handle<Object>, speed: Option<f32>) -> Result {
        let Ok(mut walk) = scene.component_mut::<WalkMode>(body) else {
            return Ok(());
        };
        let paced = self.paced.iter().position(|(paced, _)| *paced == body);
        let speed = match (speed, paced) {
            (Some(speed), Some(_)) => speed,
            (Some(speed), None) => {
                self.paced.push((body, walk.get().walk_speed));
                speed
            }
            (None, Some(paced)) => self.paced.swap_remove(paced).1,
            (None, None) => return Ok(()),
        };
        walk.edit("WalkMode.WalkSpeed", |walk| walk.walk_speed = speed)?;
        Ok(())
    }
}

pub fn respawn(scene: &mut WorldEdit, player: i64) -> std::result::Result<bool, WorldError> {
    match body_of(scene, player) {
        Some(body) => {
            scene.instance_mut(body)?.destroy()?;
            Ok(true)
        }
        None => Ok(false),
    }
}

pub fn body_of(scene: &WorldEdit, player: i64) -> Option<Handle<Object>> {
    let read = scene.read();
    let marked = |object: Handle<Object>| {
        read.instance(object).ok().is_some_and(|instance| {
            match instance.get_attribute(BODY_ATTRIBUTE.to_owned()) {
                Ok(Some(Variant::Float(id))) => id as i64 == player,
                Ok(Some(Variant::Int(id))) => id == player,
                _ => false,
            }
        })
    };
    if let Some(controlled) = read.player(player).ok().and_then(|p| p.controlled())
        && marked(controlled)
    {
        return Some(controlled);
    }
    read.get_children(read.world_root())
        .of::<Object>()
        .into_iter()
        .find(|object| marked(*object))
}

fn alive(scene: &WorldEdit, object: Handle<Object>) -> bool {
    scene.read().parent(object).ok().flatten().is_some()
}

fn spawn(mut scene: WorldEdit, mut spawner: ResMut<Spawner>) -> Result {
    take_the_fallen(&mut scene)?;
    place_arrivals(&mut scene, &mut spawner)?;
    let players = scene.read().players();
    let gone: Vec<i64> = spawner
        .bodies
        .keys()
        .copied()
        .filter(|player| !players.contains(player))
        .collect();
    for player in gone {
        if let Some(body) = spawner.bodies.remove(&player)
            && alive(&scene, body)
        {
            let _ = scene.instance_mut(body).and_then(|mut body| body.destroy());
        }
    }
    spawner.bodies.retain(|_, body| alive(&scene, *body));
    spawner.paced.retain(|(body, _)| alive(&scene, *body));
    for player in players {
        if spawner.bodies.contains_key(&player) {
            continue;
        }
        let controls_something = scene
            .read()
            .player(player)
            .ok()
            .and_then(|p| p.controlled())
            .is_some_and(|object| alive(&scene, object));
        if controls_something {
            continue;
        }
        let name = scene
            .read()
            .player_name(player)
            .unwrap_or_else(|| format!("Player{player}"));
        let start = start(&scene.read());
        let body = spawn_body(&mut scene, &name, start.at)?;
        spawner.pace(&mut scene, body, start.walk_speed)?;
        scene
            .instance_mut(body)?
            .set_attribute(BODY_ATTRIBUTE.to_owned(), Variant::Float(player as f64))?;
        scene.player_mut(player)?.control(Some(body))?;
        spawner.bodies.insert(player, body);
    }
    Ok(())
}

fn take_the_fallen(scene: &mut WorldEdit) -> Result {
    for volume in enabled(&scene.read(), KILL_VOLUME) {
        if !alive(scene, volume) {
            continue;
        }
        let inside: Vec<Handle<Object>> = match scene.read().object(volume)?.component::<Trigger>()
        {
            Ok(trigger) => trigger.inside(),
            Err(_) => {
                scene.object_mut(volume)?.add_component::<Trigger>()?;
                continue;
            }
        };
        for object in inside {
            if alive(scene, object) {
                scene.instance_mut(object)?.destroy()?;
            }
        }
    }
    Ok(())
}

fn enabled(scene: &WorldRead, component: &str) -> Vec<Handle<Object>> {
    let on = |object: &Handle<Instance>| {
        scene.component_field(*object, component, "Enabled") == Ok(FieldValue::Bool(true))
    };
    scene
        .with_component(component)
        .into_iter()
        .filter(on)
        .filter_map(|object| scene.cast::<Object>(object))
        .collect()
}

fn place_arrivals(scene: &mut WorldEdit, spawner: &mut Spawner) -> Result {
    let read = scene.read();
    let events = read.scene_events();
    let arrived = events
        .since(spawner.scene_cursor)
        .any(|event| event.kind == SceneEventKind::MainChanged);
    spawner.scene_cursor = events.end();
    if !arrived || read.arrival().spawn.is_some() {
        return Ok(());
    }
    let (start, players) = (start(&read), read.players());
    for player in players {
        let Some(controlled) = scene.read().player(player)?.controlled() else {
            continue;
        };
        if let Ok(mut movement) = scene.movement_mut(controlled) {
            movement.stand_at(start.at)?;
            spawner.pace(scene, controlled, start.walk_speed)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Start {
    at: Transform,
    walk_speed: Option<f32>,
}

fn start(scene: &WorldRead) -> Start {
    let world = scene.world_root();
    enabled(scene, SPAWN_POINT)
        .into_iter()
        .filter(|point| {
            let point = scene.instance(*point);
            point.is_ok_and(|point| point.is_descendant_of(Some(world)) == Ok(true))
        })
        .find_map(|point| {
            let walk_speed = match scene.component_field(point, SPAWN_POINT, "WalkSpeed") {
                Ok(FieldValue::Float(speed)) if speed > 0.0 => Some(speed as f32),
                _ => None,
            };
            Some(Start {
                at: scene.object(point).ok()?.stand_transform().ok()?,
                walk_speed,
            })
        })
        .unwrap_or_else(|| Start {
            at: Transform::from_position(Vec3::new(0.0, 0.5, 0.0)),
            walk_speed: None,
        })
}

pub fn spawn_body(scene: &mut WorldEdit, name: &str, start: Transform) -> Result<Handle<Object>> {
    let root = scene.read().world_root();
    let pose = Some((start.position, start.rotation));
    let body = scene.instantiate_scene(BODY_SCENE, Some(root), pose)?;
    let body = scene
        .read()
        .cast::<Object>(body)
        .ok_or(WorldError::Refused {
            operation: "spawn_body",
            reason: "the body scene's root is not an Object".into(),
        })?;
    scene.instance_mut(body)?.set_name(name.to_owned())?;
    Ok(body)
}
