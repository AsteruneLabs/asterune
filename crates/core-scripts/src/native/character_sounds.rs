use std::collections::HashMap;

use asterune_game_core::native::{
    App, CoreScript, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::world_api::{
    CharacterStateType, Handle, Instance, Object, RaycastParams, Sound, SoundGroup, Vec3, WalkMode,
    WorldError,
};

pub const SCRIPT: CoreScript = CoreScript {
    id: "character/CharacterSounds",
    package: Some("@asterune/character"),
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("character_sounds.rs"),
};

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.CharacterSounds", CharacterSounds::default());
    app.add_system("core.CharacterSounds", Stage::Update, step)?;
    Ok(())
}

const WALK_STRIDE: f64 = 1.35;
const CLIMB_STRIDE: f64 = 0.77;
const MIN_STEP_INTERVAL: f32 = 0.11;
const SOFT_LAND: f32 = 1.0;
const HEAVY_LAND: f32 = 7.0;
const WIND_START: f32 = 3.0;
const WIND_FULL: f32 = 15.0;

const CUES: &[(&str, &str, f32, bool)] = &[
    ("Jump", "asterune://sound/character/jump", 0.24, false),
    ("Land", "asterune://sound/character/land", 0.26, false),
    (
        "LandHeavy",
        "asterune://sound/character/land-heavy",
        0.42,
        false,
    ),
    (
        "FreeFall",
        "asterune://sound/character/fall-wind",
        0.30,
        true,
    ),
    ("Swim", "asterune://sound/character/swim-stroke", 0.34, true),
];

const FOOTSTEP_SETS: &[(&str, &[&str])] = &[
    (
        "Default",
        &[
            "asterune://sound/footstep/default-1",
            "asterune://sound/footstep/default-2",
            "asterune://sound/footstep/default-3",
            "asterune://sound/footstep/default-4",
        ],
    ),
    (
        "Stone",
        &[
            "asterune://sound/footstep/stone-1",
            "asterune://sound/footstep/stone-2",
            "asterune://sound/footstep/stone-3",
            "asterune://sound/footstep/stone-4",
        ],
    ),
    (
        "Wood",
        &[
            "asterune://sound/footstep/wood-1",
            "asterune://sound/footstep/wood-2",
            "asterune://sound/footstep/wood-3",
            "asterune://sound/footstep/wood-4",
        ],
    ),
    (
        "Metal",
        &[
            "asterune://sound/footstep/metal-1",
            "asterune://sound/footstep/metal-2",
            "asterune://sound/footstep/metal-3",
            "asterune://sound/footstep/metal-4",
        ],
    ),
    (
        "Grass",
        &[
            "asterune://sound/footstep/grass-1",
            "asterune://sound/footstep/grass-2",
            "asterune://sound/footstep/grass-3",
            "asterune://sound/footstep/grass-4",
        ],
    ),
    (
        "Gravel",
        &[
            "asterune://sound/footstep/gravel-1",
            "asterune://sound/footstep/gravel-2",
            "asterune://sound/footstep/gravel-3",
            "asterune://sound/footstep/gravel-4",
        ],
    ),
    (
        "Sand",
        &[
            "asterune://sound/footstep/sand-1",
            "asterune://sound/footstep/sand-2",
            "asterune://sound/footstep/sand-3",
            "asterune://sound/footstep/sand-4",
        ],
    ),
    (
        "Snow",
        &[
            "asterune://sound/footstep/snow-1",
            "asterune://sound/footstep/snow-2",
            "asterune://sound/footstep/snow-3",
            "asterune://sound/footstep/snow-4",
        ],
    ),
    (
        "Ice",
        &[
            "asterune://sound/footstep/ice-1",
            "asterune://sound/footstep/ice-2",
            "asterune://sound/footstep/ice-3",
            "asterune://sound/footstep/ice-4",
        ],
    ),
    (
        "Carpet",
        &[
            "asterune://sound/footstep/carpet-1",
            "asterune://sound/footstep/carpet-2",
            "asterune://sound/footstep/carpet-3",
            "asterune://sound/footstep/carpet-4",
        ],
    ),
];

fn footstep_set(material: &str) -> &'static str {
    match material {
        "Wood" | "WoodPlanks" | "Parquet" | "Plywood" | "Bark" | "Cork" | "Wicker" => "Wood",
        "Concrete" | "Brick" | "Plaster" | "Stucco" | "Tiles" | "Terracotta" | "RoofShingles"
        | "Asphalt" | "Pavers" | "Cobblestone" | "Marble" | "Granite" | "Slate" | "Limestone"
        | "Sandstone" | "Basalt" | "Rock" | "Obsidian" | "Crystal" | "Glass" | "Ceramic" => "Stone",
        "Metal" | "BrushedMetal" | "Chrome" | "PaintedMetal" | "CorrugatedMetal" | "TreadPlate"
        | "Rust" | "Copper" | "Gold" | "Chainlink" => "Metal",
        "Grass" | "Moss" | "Foliage" | "Ground" | "Mud" | "Hay" | "Thatch" | "Water" => "Grass",
        "Gravel" | "Lava" => "Gravel",
        "Sand" => "Sand",
        "Snow" => "Snow",
        "Ice" => "Ice",
        "Fabric" | "Denim" | "Wool" | "Carpet" | "Leather" => "Carpet",
        _ => "Default",
    }
}

const CONFIG: &[(&str, f64)] = &[
    ("Enabled", 1.0),
    ("Footsteps", 1.0),
    ("Volume", 1.0),
    ("WalkStride", WALK_STRIDE),
    ("ClimbStride", CLIMB_STRIDE),
    ("PitchJitter", 0.07),
    ("FootstepVolume", 0.20),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Pose {
    #[default]
    Standing,
    Running,
    Jumping,
    FreeFall,
    Climbing,
    Swimming,
    Seated,
    PlatformStanding,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Sample {
    asset: String,
    volume: Option<f32>,
    speed: Option<f32>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Voice {
    model: Handle<Object>,
    head: Handle<Object>,
    #[serde(default)]
    walk: f32,
    #[serde(default)]
    state: Option<u8>,
    cues: HashMap<String, Handle<Sound>>,
    voices: Vec<Handle<Sound>>,
    next_voice: usize,
    authored: HashMap<String, f32>,
    written: HashMap<String, f32>,
    last_sample: Option<Sample>,
    pose: Pose,
    speed: f32,
    distance: f64,
    step_cooldown: f32,
    step_due: bool,
    apex: Option<f32>,
    last_height: Option<f32>,
    config: HashMap<String, f64>,
    seed: u64,
    #[serde(default)]
    animation_cursor: u64,
    #[serde(default)]
    marked: bool,
    #[serde(default)]
    landed: u32,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct CharacterSounds {
    voice: Option<Voice>,
}

fn step(mut scene: WorldEdit, time: Res<Time>, mut sounds: ResMut<CharacterSounds>) -> Result {
    let wanted = scene
        .local_player_id()
        .and_then(|player| scene.body(player))
        .filter(|model| scene.read().movement(*model).is_ok());
    let same =
        matches!((&sounds.voice, wanted), (Some(voice), Some(model)) if voice.model == model);
    if !same {
        sounds.voice = None;
        if let Some(model) = wanted {
            sounds.voice = Voice::start(&mut scene, model)?;
        }
    }
    let Some(voice) = &mut sounds.voice else {
        return Ok(());
    };
    voice.read_config(&scene);
    voice.feet(&scene);
    voice.observe(&mut scene)?;
    voice.post_simulation(&mut scene, time.dt())?;
    Ok(())
}

impl Voice {
    fn start(
        scene: &mut WorldEdit,
        model: Handle<Object>,
    ) -> std::result::Result<Option<Self>, WorldError> {
        let Some(head) = scene.find_first_child::<Object>(model, "Head")? else {
            return Ok(None);
        };
        let group = scene
            .read()
            .service(asterune_game_core::instance::ClassId::Audio)
            .and_then(|service| {
                scene
                    .read()
                    .find_first_child::<SoundGroup>(service, "CharacterSounds")
                    .ok()
                    .flatten()
            });
        let config = scene
            .read()
            .find_first_child::<Instance>(model, "CharacterSounds")?;
        let walk = scene
            .read()
            .component::<WalkMode>(model)
            .map_or(0.0, |walk| walk.walk_speed);
        let mut voice = Self {
            model,
            head,
            walk,
            state: None,
            cues: HashMap::new(),
            voices: Vec::new(),
            next_voice: 0,
            authored: HashMap::new(),
            written: HashMap::new(),
            last_sample: None,
            pose: Pose::Standing,
            speed: 0.0,
            distance: 0.0,
            step_cooldown: 0.0,
            step_due: false,
            apex: None,
            last_height: None,
            config: CONFIG
                .iter()
                .map(|(name, value)| ((*name).to_owned(), *value))
                .collect(),
            seed: (model.id() ^ 0x5851_f42d_4c95_7f2d) | 1,
            animation_cursor: scene.animation_events_since(u64::MAX).1,
            marked: false,
            landed: 0,
        };
        voice.read_config(scene);
        for (name, asset, volume, looped) in CUES {
            let mut asset = (*asset).to_owned();
            let mut volume = *volume;
            if let Some(config) = config
                && let Some(custom) = scene.find_first_child::<Sound>(config, name)?
                && let Ok(custom) = scene.sound(custom)
                && !custom.asset().is_empty()
            {
                asset = custom.asset().to_owned();
                volume = custom.volume();
            }
            let sound = new_sound(scene, head, name, &asset, volume, *looped, group)?;
            voice.cues.insert((*name).to_owned(), sound);
        }
        let footstep_volume = voice.setting("FootstepVolume") as f32;
        for index in 1..=3 {
            let sound = new_sound(
                scene,
                head,
                &format!("Footstep{index}"),
                "",
                footstep_volume,
                false,
                group,
            )?;
            voice.voices.push(sound);
        }
        Ok(Some(voice))
    }

    fn setting(&self, name: &str) -> f64 {
        self.config.get(name).copied().unwrap_or(0.0)
    }

    fn enabled(&self) -> bool {
        self.setting("Enabled") != 0.0
    }

    fn read_config(&mut self, scene: &WorldEdit) {
        let folder = scene
            .read()
            .find_first_child::<Instance>(self.model, "CharacterSounds")
            .ok()
            .flatten();
        for (name, fallback) in CONFIG {
            let value = folder.and_then(|folder| {
                scene.attribute_number(folder, name).or_else(|| {
                    scene
                        .attribute_bool(folder, name)
                        .map(|on| if on { 1.0 } else { 0.0 })
                })
            });
            self.config
                .insert((*name).to_owned(), value.unwrap_or(*fallback));
        }
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed >> 12;
        self.seed ^= self.seed << 25;
        self.seed ^= self.seed >> 27;
        ((self.seed.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as f32) / (1u64 << 24) as f32
    }

    fn jitter(&mut self, amount: f32) -> f32 {
        1.0 + (self.random() * 2.0 - 1.0) * amount
    }

    fn height(&self, scene: &WorldEdit) -> f32 {
        scene
            .object(self.head)
            .map_or(0.0, |head| head.position().y)
    }

    fn scale(&self, scene: &WorldEdit) -> f64 {
        scene
            .object(self.model)
            .ok()
            .map(|model| model.scale())
            .filter(|scale| *scale > 0.0)
            .map_or(1.0, f64::from)
    }

    fn set_volume(
        &mut self,
        scene: &mut WorldEdit,
        key: &'static str,
        factor: f32,
    ) -> std::result::Result<(), WorldError> {
        let sound = self.cues[key];
        let current = scene.sound(sound)?.volume();
        let key = key.to_owned();
        let changed_by_place = self
            .written
            .get(&key)
            .is_none_or(|last| (current - last).abs() > 1e-4);
        if changed_by_place {
            self.authored.insert(key.clone(), current);
        }
        let value = self.authored[&key] * factor * self.setting("Volume") as f32;
        self.written.insert(key, value);
        scene.sound_mut(sound)?.set_volume(value)
    }

    fn play_cue(
        &mut self,
        scene: &mut WorldEdit,
        key: &'static str,
        factor: f32,
    ) -> std::result::Result<(), WorldError> {
        if !self.enabled() {
            return Ok(());
        }
        self.set_volume(scene, key, factor)?;
        let speed = self.jitter(self.setting("PitchJitter") as f32);
        let mut cue = scene.sound_mut(self.cues[key])?;
        cue.set_playback_speed(speed)?;
        cue.play()
    }

    fn stop_cue(
        &self,
        scene: &mut WorldEdit,
        key: &'static str,
    ) -> std::result::Result<(), WorldError> {
        let mut cue = scene.sound_mut(self.cues[key])?;
        if cue.get().is_playing() {
            cue.stop()?;
        }
        Ok(())
    }

    fn stop_loops(&self, scene: &mut WorldEdit) -> std::result::Result<(), WorldError> {
        self.stop_cue(scene, "FreeFall")?;
        self.stop_cue(scene, "Swim")
    }

    fn samples(&self, scene: &WorldEdit, material: &str) -> Vec<Sample> {
        let mapped = footstep_set(material);
        let family = FOOTSTEP_SETS
            .iter()
            .find(|(name, _)| *name == mapped)
            .or_else(|| FOOTSTEP_SETS.first())
            .map(|(_, assets)| {
                assets
                    .iter()
                    .map(|asset| Sample {
                        asset: (*asset).to_owned(),
                        volume: None,
                        speed: None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let read = scene.read();
        let overrides = read
            .find_first_child::<Instance>(self.model, "CharacterSounds")
            .ok()
            .flatten()
            .and_then(|config| {
                read.find_first_child::<Instance>(config, "Footsteps")
                    .ok()
                    .flatten()
            });
        let folder = overrides.and_then(|overrides| {
            [material, mapped, "Default"].into_iter().find_map(|name| {
                read.find_first_child::<Instance>(overrides, name)
                    .ok()
                    .flatten()
            })
        });
        let replacement: Vec<Sample> = folder
            .map(|folder| {
                read.get_children(folder)
                    .of::<Sound>()
                    .into_iter()
                    .filter_map(|sound| {
                        let sound = read.sound(sound).ok()?;
                        (!sound.asset().is_empty()).then(|| Sample {
                            asset: sound.asset().to_owned(),
                            volume: Some(sound.volume()),
                            speed: Some(sound.playback_speed()),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if replacement.is_empty() {
            family
        } else {
            replacement
        }
    }

    fn play_footstep(
        &mut self,
        scene: &mut WorldEdit,
        weight: f32,
    ) -> std::result::Result<(), WorldError> {
        if !self.enabled() || self.setting("Footsteps") == 0.0 {
            return Ok(());
        }
        let material = self.floor_material(scene);
        let material = material.as_deref().unwrap_or("Default");
        let samples = self.samples(scene, material);
        if samples.is_empty() {
            return Ok(());
        }
        let pick = |voice: &mut Self| {
            let index = (voice.random() * samples.len() as f32) as usize;
            samples[index.min(samples.len() - 1)].clone()
        };
        let mut sample = pick(self);
        if self.last_sample.as_ref() == Some(&sample) && samples.len() > 1 {
            sample = pick(self);
        }
        self.last_sample = Some(sample.clone());
        let voice = self.voices[self.next_voice];
        self.next_voice = (self.next_voice + 1) % self.voices.len();
        let volume = sample
            .volume
            .unwrap_or(self.setting("FootstepVolume") as f32)
            * weight
            * self.setting("Volume") as f32;
        let speed = sample.speed.unwrap_or(1.0) * self.jitter(self.setting("PitchJitter") as f32);
        let mut voice = scene.sound_mut(voice)?;
        voice.set_asset(sample.asset)?;
        voice.set_volume(volume)?;
        voice.set_playback_speed(speed)?;
        voice.play()
    }

    fn effort(&self, speed: f32) -> f32 {
        if self.walk > 0.0 {
            speed / self.walk
        } else {
            1.0
        }
    }

    fn step_weight(&mut self, speed: f32) -> f32 {
        (0.35 + 0.65 * self.effort(speed)).clamp(0.2, 1.25) * self.jitter(0.12)
    }

    fn land(&mut self, scene: &mut WorldEdit) -> std::result::Result<(), WorldError> {
        let height = self.height(scene);
        let drop = self
            .apex
            .take()
            .map_or(0.0, |apex| (apex - height).max(0.0));
        self.stop_loops(scene)?;
        if !self.enabled() {
            return Ok(());
        }
        if drop < SOFT_LAND {
            self.play_footstep(scene, 0.9)?;
            self.step_cooldown = MIN_STEP_INTERVAL;
            return Ok(());
        }
        let name = if drop >= HEAVY_LAND {
            "LandHeavy"
        } else {
            "Land"
        };
        let reach = ((drop - SOFT_LAND) / (HEAVY_LAND - SOFT_LAND)).clamp(0.0, 1.0);
        self.play_cue(scene, name, 0.6 + 0.4 * reach)
    }

    fn floor_material(&self, scene: &WorldEdit) -> Option<String> {
        let read = scene.read();
        let root = read.movement(self.model).ok()?.root()?;
        let from = read.object(root).ok()?.position();
        let hit = read.raycast(
            from,
            Vec3::new(0.0, -4.0, 0.0),
            &RaycastParams::default().excluding(self.model),
        )?;
        Some(
            asterune_game_core::world_api::Material::from_index(hit.material)
                .name()
                .to_owned(),
        )
    }

    fn feet(&mut self, scene: &WorldEdit) {
        use asterune_game_core::animation::GraphEvent;
        use asterune_game_core::world_api::{AnimationEventKind, AnimationSource, AnimationTarget};
        let (events, cursor) = scene.animation_events_since(self.animation_cursor);
        self.animation_cursor = cursor;
        let target = AnimationTarget::Model(self.model.id());
        for event in events {
            let name = match (&event.kind, event.source) {
                (
                    AnimationEventKind::Graph(GraphEvent::Marker { name, .. }),
                    AnimationSource::Graph(graph),
                ) if scene.graph_target(graph) == Some(target) => name,
                (AnimationEventKind::MarkerReached { name, .. }, AnimationSource::Track(track))
                    if scene
                        .track(track)
                        .is_some_and(|track| track.target() == target) =>
                {
                    name
                }
                _ => continue,
            };
            if name == "LeftFoot" || name == "RightFoot" {
                self.marked = true;
                self.landed += 1;
            }
        }
    }

    fn observe(&mut self, scene: &mut WorldEdit) -> std::result::Result<(), WorldError> {
        type S = CharacterStateType;
        let read = scene.read();
        let Ok(movement) = read.movement(self.model) else {
            return Ok(());
        };
        let (state, velocity) = (movement.state(), movement.velocity());
        let previous = self.state.and_then(S::from_u8);
        self.state = Some(state.value());
        let horizontal = Vec3::new(velocity.x, 0.0, velocity.z).length();
        let entered = previous != Some(state);
        match state {
            S::Running | S::RunningNoPhysics | S::Landed => {
                if entered && (state == S::Landed || self.apex.is_some()) {
                    self.land(scene)?;
                }
                self.speed = horizontal;
                if horizontal > 0.01 {
                    if self.pose != Pose::Running {
                        self.step_due = self.step_cooldown <= 0.0;
                        self.distance = 0.0;
                    }
                    self.pose = Pose::Running;
                } else {
                    self.pose = Pose::Standing;
                    self.distance = 0.0;
                }
            }
            S::Jumping if entered => {
                self.pose = Pose::Jumping;
                self.apex = Some(self.height(scene));
                self.play_cue(scene, "Jump", 1.0)?;
            }
            S::Freefall if entered => {
                self.pose = Pose::FreeFall;
                if self.apex.is_none() {
                    self.apex = Some(self.height(scene));
                }
            }
            S::Climbing => {
                self.speed = velocity.length();
                self.pose = Pose::Climbing;
                self.apex = None;
            }
            S::Swimming => {
                self.speed = velocity.length();
                self.pose = Pose::Swimming;
                self.apex = None;
            }
            S::Seated if entered => {
                self.pose = Pose::Seated;
                self.stop_loops(scene)?;
            }
            S::PlatformStanding | S::Physics | S::Ragdoll | S::FallingDown if entered => {
                self.pose = Pose::PlatformStanding;
                self.stop_loops(scene)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn post_simulation(
        &mut self,
        scene: &mut WorldEdit,
        dt: f32,
    ) -> std::result::Result<(), WorldError> {
        let alive = scene.read().parent(self.model).ok().flatten().is_some()
            && scene.read().parent(self.head).ok().flatten().is_some();
        if !alive {
            return if scene.read().parent(self.head).is_ok() {
                self.stop_loops(scene)
            } else {
                Ok(())
            };
        }
        self.step_cooldown = (self.step_cooldown - dt).max(0.0);
        let height = self.height(scene);
        if matches!(self.pose, Pose::Jumping | Pose::FreeFall) {
            self.apex = Some(self.apex.map_or(height, |apex| apex.max(height)));
        }
        self.last_height = Some(height);
        let landed = std::mem::take(&mut self.landed);
        if self.pose == Pose::Running && self.marked {
            if landed > 0 && self.step_cooldown <= 0.0 {
                self.step_cooldown = MIN_STEP_INTERVAL;
                let weight = self.step_weight(self.speed);
                self.play_footstep(scene, weight)?;
            }
        } else if matches!(self.pose, Pose::Running | Pose::Climbing) {
            let stride = if self.pose == Pose::Climbing {
                self.setting("ClimbStride")
            } else {
                self.setting("WalkStride")
            } * self.scale(scene);
            self.distance += f64::from(self.speed * dt);
            if self.distance >= stride {
                self.distance -= stride;
                self.step_due = true;
            }
            if self.step_due && self.step_cooldown <= 0.0 {
                self.step_due = false;
                self.step_cooldown = MIN_STEP_INTERVAL;
                let climbing = if self.pose == Pose::Climbing {
                    0.6
                } else {
                    1.0
                };
                let weight = self.step_weight(self.speed) * climbing;
                self.play_footstep(scene, weight)?;
            }
        } else {
            self.step_due = false;
        }
        let wind = self.cues["FreeFall"];
        if self.pose == Pose::FreeFall && self.enabled() {
            let drop = self.apex.map_or(0.0, |apex| (apex - height).max(0.0));
            let reach = ((drop - WIND_START) / (WIND_FULL - WIND_START)).clamp(0.0, 1.0);
            self.set_volume(scene, "FreeFall", reach)?;
            let mut cue = scene.sound_mut(wind)?;
            cue.set_playback_speed(0.85 + reach * 0.4)?;
            if reach > 0.0 && !cue.get().is_playing() {
                cue.play()?;
            }
        } else {
            self.stop_cue(scene, "FreeFall")?;
        }
        if self.pose == Pose::Swimming && self.enabled() {
            let stroke = self.effort(self.speed).clamp(0.0, 1.0);
            self.set_volume(scene, "Swim", 0.35 + 0.65 * stroke)?;
            let mut cue = scene.sound_mut(self.cues["Swim"])?;
            cue.set_playback_speed(0.9 + stroke * 0.35)?;
            if !cue.get().is_playing() {
                cue.play()?;
            }
        } else {
            self.stop_cue(scene, "Swim")?;
        }
        Ok(())
    }
}

fn new_sound(
    scene: &mut WorldEdit,
    head: Handle<Object>,
    name: &str,
    asset: &str,
    volume: f32,
    looped: bool,
    group: Option<Handle<SoundGroup>>,
) -> std::result::Result<Handle<Sound>, WorldError> {
    let sound: Handle<Sound> = scene.create(head)?;
    scene.set_name(sound, name)?;
    let mut edit = scene.sound_mut(sound)?;
    edit.set_asset(asset.to_owned())?;
    edit.set_volume(volume)?;
    edit.set_looped(looped)?;
    edit.set_rolloff(2.0, 40.0)?;
    if group.is_some() {
        edit.set_sound_group(group)?;
    }
    Ok(sound)
}
