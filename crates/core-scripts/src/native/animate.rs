use asterune_game_core::native::{
    App, CoreScript, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::world_api::{
    AnimationGraph, AnimationTarget, CharacterStateType, GraphId, Handle, Instance, Object, Quat,
    Vec2, Vec3, WorldError,
};

pub const SCRIPT: CoreScript = CoreScript {
    id: "character/Animate",
    package: Some("@asterune/character"),
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("animate.rs"),
};

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.Animate", Animate::default());
    app.add_system("core.Animate", Stage::BeforeAnimation, step)?;
    Ok(())
}

pub const GRAPH_SCENE: &str = "@asterune/character:Animations";

const MODE_GROUND: f32 = 0.0;
const MODE_AIR: f32 = 1.0;
const MODE_SWIM: f32 = 2.0;
const MODE_CLIMB: f32 = 3.0;
const MODE_SEATED: f32 = 5.0;

const MOVING: f32 = 0.2;
const TICK: f32 = 0.1;
const STILL: f32 = 0.5;
const LANDING: f32 = 0.05;
const RESTING: f32 = 0.25;
const HEADED: f32 = 0.3;
const BACKWARDS: f32 = 100.0;
const SIDEWAYS: f32 = 10.0;

const TRIGGERS: &[&str] = &[
    "Jump", "Wave", "Point", "Cheer", "Laugh", "Dance1", "Dance2", "Dance3",
];

const EMOTES: &[(&str, &str)] = &[
    ("wave", "Wave"),
    ("point", "Point"),
    ("cheer", "Cheer"),
    ("laugh", "Laugh"),
    ("dance1", "Dance1"),
    ("dance2", "Dance2"),
    ("dance3", "Dance3"),
];

const DANCES: [&str; 3] = ["Dance1", "Dance2", "Dance3"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Pose {
    #[default]
    Standing,
    Running,
    Jumping,
    FreeFall,
    Climbing,
    Seated,
    Swimming,
}

impl Pose {
    fn mode(self) -> f32 {
        match self {
            Self::Standing | Self::Running => MODE_GROUND,
            Self::Jumping | Self::FreeFall => MODE_AIR,
            Self::Swimming => MODE_SWIM,
            Self::Climbing => MODE_CLIMB,
            Self::Seated => MODE_SEATED,
        }
    }
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Seen {
    root: Option<[f32; 3]>,
    speed: f32,
    rise: f32,
    fell: bool,
    still: f32,
    #[serde(default)]
    going: [f32; 2],
    #[serde(default)]
    backwards: bool,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Cycle {
    state: String,
    count: i64,
}

impl Cycle {
    fn renewed(&mut self, state: Option<&str>, progress: f32) -> bool {
        let state = state.unwrap_or("");
        let count = progress.floor() as i64;
        let renewed = self.state != state || count > self.count;
        if self.state != state {
            self.state = state.to_owned();
        }
        self.count = count;
        renewed
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Body {
    model: Handle<Object>,
    player: i64,
    source: Handle<AnimationGraph>,
    graph: GraphId,
    seen: Seen,
    pose: Pose,
    base: Cycle,
    emote: Cycle,
    fired: bool,
    tick: f32,
    seed: u64,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Animate {
    bodies: Vec<Body>,
    library: Option<Handle<AnimationGraph>>,
    chat_cursor: u64,
    emote_cursor: u64,
}

fn step(mut scene: WorldEdit, time: Res<Time>, mut animate: ResMut<Animate>) -> Result {
    let (chat, chat_cursor) = scene.chat_since(animate.chat_cursor);
    let (emotes, emote_cursor) = scene.emote_requests_since(animate.emote_cursor);
    animate.chat_cursor = chat_cursor;
    animate.emote_cursor = emote_cursor;

    let wanted = movement_bodies(&scene);
    let mut kept = Vec::with_capacity(wanted.len());
    for old in std::mem::take(&mut animate.bodies) {
        if wanted.iter().any(|(_, model)| *model == old.model) {
            kept.push(old);
        } else {
            scene.destroy_graph(old.graph);
        }
    }
    for (player, model) in wanted {
        if kept.iter().any(|body| body.model == model) {
            continue;
        }
        let Some(source) = graph_for(&mut scene, model, &mut animate.library) else {
            continue;
        };
        kept.push(Body::start(&mut scene, player, model, source)?);
    }
    animate.bodies = kept;
    let dt = time.dt();
    for index in 0..animate.bodies.len() {
        let model = animate.bodies[index].model;
        if scene.read().parent(model).ok().flatten().is_none() {
            continue;
        }
        let body = &mut animate.bodies[index];
        body.tick += dt;
        if body.tick >= TICK {
            body.tick %= TICK;
            let wanted = graph_for(&mut scene, model, &mut animate.library);
            let body = &mut animate.bodies[index];
            if let Some(source) = wanted
                && (source != body.source || scene.graph_target(body.graph).is_none())
            {
                scene.destroy_graph(body.graph);
                let player = body.player;
                *body = Body::start(&mut scene, player, model, source)?;
            }
        }
        let body = &mut animate.bodies[index];
        body.let_go(&mut scene);
        body.observe(&mut scene, dt);
        for message in &chat {
            if message.player_id == body.player
                && let Some(emote) = chat_emote(&message.message)
            {
                body.emote(&mut scene, emote);
            }
        }
        for request in &emotes {
            if request.player_id == body.player {
                body.emote(&mut scene, &request.emote);
            }
        }
        body.vary(&mut scene);
    }
    Ok(())
}

fn movement_bodies(scene: &WorldEdit) -> Vec<(i64, Handle<Object>)> {
    let read = scene.read();
    read.objects_with::<asterune_game_core::instance::MovementComponent>()
        .into_iter()
        .filter(|object| {
            read.object(*object).is_ok_and(|object| {
                object.has_component::<asterune_game_core::world_api::Animator>()
            })
        })
        .filter(|object| !animates_itself(scene, *object))
        .filter(|object| !read.animated_elsewhere(*object))
        .map(|object| {
            let player = scene
                .attribute_number(object, crate::native::character_spawn::BODY_ATTRIBUTE)
                .map_or(0, |id| id as i64);
            (player, object)
        })
        .collect()
}

fn graph_for(
    scene: &mut WorldEdit,
    model: Handle<Object>,
    library: &mut Option<Handle<AnimationGraph>>,
) -> Option<Handle<AnimationGraph>> {
    let own = scene
        .get_children(model)
        .of::<AnimationGraph>()
        .into_iter()
        .next();
    own.or_else(|| character_graph(scene, library))
}

fn character_graph(
    scene: &mut WorldEdit,
    held: &mut Option<Handle<AnimationGraph>>,
) -> Option<Handle<AnimationGraph>> {
    if let Some(graph) = *held
        && scene.read().class_of(graph).is_some()
    {
        return Some(graph);
    }
    let made = scene.instantiate_scene(GRAPH_SCENE, None, None).ok()?;
    let graph = Handle::<AnimationGraph>::new(made.scene(), made.id());
    if scene.read().class_of(graph) != Some(asterune_game_core::instance::ClassId::AnimationGraph) {
        let _ = scene.destroy(made);
        return None;
    }
    *held = Some(graph);
    Some(graph)
}

fn chat_emote(message: &str) -> Option<&str> {
    message
        .strip_prefix("/e ")
        .or_else(|| message.strip_prefix("/emote "))
        .map(str::trim)
        .filter(|emote| !emote.is_empty())
}

fn animates_itself(scene: &WorldEdit, model: Handle<Object>) -> bool {
    let read = scene.read();
    let scripted = read
        .find_first_child::<Instance>(model, "Animate")
        .ok()
        .flatten()
        .and_then(|animate| read.instance(animate).ok())
        .is_some_and(|animate| {
            matches!(
                animate.class_name().as_str(),
                "Script" | "LocalScript" | "ModuleScript"
            )
        });
    let opted_out = read.instance(model).ok().is_some_and(|model| {
        matches!(
            model.get_attribute("NoDefaultAnimate".to_owned()),
            Ok(Some(asterune_game_core::reflection::Variant::Bool(true)))
        )
    });
    scripted || opted_out
}

impl Body {
    fn start(
        scene: &mut WorldEdit,
        player: i64,
        model: Handle<Object>,
        source: Handle<AnimationGraph>,
    ) -> std::result::Result<Self, WorldError> {
        let graph = scene.load_graph(AnimationTarget::Model(model.id()), source)?;
        Ok(Self {
            model,
            player,
            source,
            graph,
            seen: Seen::default(),
            pose: Pose::Standing,
            base: Cycle::default(),
            emote: Cycle::default(),
            fired: false,
            tick: 0.0,
            seed: (model.id() ^ 0x9e37_79b9_7f4a_7c15) | 1,
        })
    }

    fn random(&mut self) -> f64 {
        self.seed ^= self.seed >> 12;
        self.seed ^= self.seed << 25;
        self.seed ^= self.seed >> 27;
        (self.seed.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn set(&self, scene: &mut WorldEdit, name: &str, value: f32) {
        if scene
            .graph_parameter(self.graph, name)
            .is_some_and(|now| now != value)
        {
            let _ = scene.set_graph_parameter(self.graph, name, value);
        }
    }

    fn fire(&mut self, scene: &mut WorldEdit, name: &str) {
        if scene.graph_parameter(self.graph, name).is_some()
            && scene.fire_graph_trigger(self.graph, name).is_ok()
        {
            self.fired = true;
        }
    }

    fn let_go(&mut self, scene: &mut WorldEdit) {
        if std::mem::take(&mut self.fired) {
            for trigger in TRIGGERS {
                self.set(scene, trigger, 0.0);
            }
        }
    }

    fn scale(&self, scene: &WorldEdit) -> f32 {
        scene
            .object(self.model)
            .ok()
            .map(|model| model.scale())
            .filter(|scale| *scale > 0.0)
            .unwrap_or(1.0)
    }

    fn observe(&mut self, scene: &mut WorldEdit, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let (state, grounded, velocity, root, turns) = {
            let read = scene.read();
            let Ok(movement) = read.movement(self.model) else {
                return;
            };
            let state = movement.state();
            (
                state,
                movement.grounded(),
                movement.velocity(),
                movement
                    .root()
                    .and_then(|root| read.object(root).ok().map(|part| part.transform())),
                movement.auto_rotate() && !movement.face_camera(),
            )
        };
        let Some(root) = root else {
            return;
        };
        let (root, facing) = (root.position, root.rotation);
        let mut across = Vec2::ZERO;
        let mut vertical = 0.0;
        if let Some([x, y, z]) = self.seen.root {
            let moved = root - Vec3::new(x, y, z);
            let speed = Vec2::new(moved.x, moved.z).length() / dt;
            if speed < 200.0 {
                across = Vec2::new(moved.x, moved.z) / dt;
                vertical = moved.y / dt;
                self.seen.speed += (speed - self.seen.speed) * (dt * 20.0).min(1.0);
                self.seen.rise += (vertical - self.seen.rise) * (dt * 10.0).min(1.0);
            }
        }
        if grounded {
            across = Vec2::new(velocity.x, velocity.z);
            self.seen.speed = across.length();
        }
        let going = Vec2::from_array(self.seen.going);
        self.seen.going = going.lerp(across, (dt * 24.0).min(1.0)).to_array();
        self.seen.root = Some(root.to_array());
        let moving = self.seen.speed > MOVING;
        let ground = if moving {
            Pose::Running
        } else {
            Pose::Standing
        };
        if state == CharacterStateType::Seated {
            self.pose = Pose::Seated;
        } else if state == CharacterStateType::Swimming {
            self.pose = Pose::Swimming;
        } else if state == CharacterStateType::Climbing {
            self.pose = Pose::Climbing;
        } else if matches!(self.pose, Pose::Jumping | Pose::FreeFall) {
            self.seen.fell |= vertical < -STILL;
            self.seen.still = if vertical.abs() < STILL {
                self.seen.still + dt
            } else {
                0.0
            };
            let landed = grounded
                || (self.seen.fell && self.seen.still >= LANDING)
                || self.seen.still >= RESTING;
            if landed {
                self.pose = ground;
                self.seen.rise = 0.0;
            } else if self.seen.rise < -3.0 {
                self.pose = Pose::FreeFall;
            }
        } else if !grounded && self.seen.rise > 2.0 {
            self.pose = Pose::Jumping;
            self.take_off(false);
            self.fire(scene, "Jump");
        } else if !grounded && self.seen.rise < -3.0 {
            self.pose = Pose::FreeFall;
            self.take_off(true);
        } else {
            self.pose = ground;
        }
        let scale = self.scale(scene);
        self.set(scene, "Mode", self.pose.mode());
        let speed = if moving { self.seen.speed / scale } else { 0.0 };
        self.set(scene, "Speed", speed);
        let heading = if turns || self.pose != Pose::Running {
            self.seen.backwards = false;
            0.0
        } else {
            self.heading(facing)
        };
        self.set(scene, "Heading", heading);
        let backwards = if self.seen.backwards { 1.0 } else { 0.0 };
        self.set(scene, "Backwards", backwards);
        let climb = if self.pose == Pose::Climbing {
            self.seen.rise.abs() / scale
        } else {
            0.0
        };
        self.set(scene, "ClimbSpeed", climb);
    }

    fn heading(&mut self, facing: Quat) -> f32 {
        let [x, z] = self.seen.going;
        let local = facing.inverse() * Vec3::new(x, 0.0, z);
        if Vec2::new(local.x, local.z).length() < HEADED {
            self.seen.backwards = false;
            return 0.0;
        }
        let angle = (-local.x).atan2(-local.z).to_degrees();
        let past = if self.seen.backwards {
            BACKWARDS - 2.0 * SIDEWAYS
        } else {
            BACKWARDS
        };
        self.seen.backwards = angle.abs() > past;
        if self.seen.backwards {
            (angle - 180.0 * angle.signum()).round()
        } else {
            angle.round()
        }
    }

    fn take_off(&mut self, falling: bool) {
        self.seen.fell = falling;
        self.seen.still = 0.0;
    }

    fn emote(&mut self, scene: &mut WorldEdit, emote: &str) {
        if self.pose != Pose::Standing {
            return;
        }
        let trigger = if emote == "dance" {
            let index = (self.random() * DANCES.len() as f64) as usize;
            DANCES[index.min(DANCES.len() - 1)]
        } else {
            match EMOTES.iter().find(|(name, _)| *name == emote) {
                Some((_, trigger)) => trigger,
                None => return,
            }
        };
        self.fire(scene, trigger);
    }

    fn vary(&mut self, scene: &mut WorldEdit) {
        let idle = {
            let state = scene.graph_state(self.graph, "Base");
            let progress = scene.graph_progress(self.graph, "Base").unwrap_or(0.0);
            self.base.renewed(state, progress) && state == Some("Idle")
        };
        if idle {
            let variant = if self.random() < 0.1 { 1.0 } else { 0.0 };
            self.set(scene, "IdleVariant", variant);
        }
        let dance = {
            let state = scene.graph_state(self.graph, "Emote");
            let progress = scene.graph_progress(self.graph, "Emote").unwrap_or(0.0);
            self.emote.renewed(state, progress)
                && state.is_some_and(|state| state.starts_with("Dance"))
        };
        if dance {
            let variant = (self.random() * 3.0).floor().min(2.0) as f32;
            self.set(scene, "DanceVariant", variant);
        }
    }
}
