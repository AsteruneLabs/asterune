use anyhow::{Result, anyhow};
use asterune_game_core::instance::InstanceId;
use asterune_game_core::instance::object::Destructible;
use asterune_geometry::fracture::Pattern;
use glam::Vec3;
use serde_json::{Value, json};

use crate::document::StudioDocument;
use crate::host::StudioHost;
use crate::tasks::{Commit, TaskContext, TaskError};
use asterune_engine::HostBridge;
use asterune_game_core::Payload;

fn target(document: &StudioDocument, payload: &Value) -> Result<InstanceId> {
    let id = payload
        .uint("id")
        .or_else(|| document.selection().next())
        .ok_or_else(|| anyhow!("select an Object to fracture"))?;
    let arena = document.arena();
    let is_destructible = |id: InstanceId| {
        arena
            .object(id)
            .is_some_and(|object| object.destructible().is_some())
    };
    if is_destructible(id) {
        return Ok(id);
    }
    let mut at = id;
    for _ in 0..2 {
        match arena.get(at).and_then(|node| node.parent) {
            Some(parent) if is_destructible(parent) => return Ok(parent),
            Some(parent) => at = parent,
            None => break,
        }
    }
    Ok(id)
}

fn settings(
    document: &StudioDocument,
    id: InstanceId,
    payload: &Value,
) -> Result<Option<Destructible>> {
    let pattern = payload.text("pattern");
    let pieces = payload.float("pieces");
    let seed = payload.float("seed");
    if pattern.is_none() && pieces.is_none() && seed.is_none() {
        return Ok(None);
    }
    let mut settings = document
        .arena()
        .object(id)
        .and_then(|object| object.destructible().cloned())
        .unwrap_or_default();
    if let Some(name) = pattern {
        let index = Pattern::ALL
            .iter()
            .position(|pattern| pattern.name().eq_ignore_ascii_case(name))
            .ok_or_else(|| {
                anyhow!(
                    "Unknown fracture pattern {name:?}. Use Voronoi, Clustered, Slices, or Points"
                )
            })?;
        settings.pattern = index as u8;
    }
    if let Some(pieces) = pieces {
        settings.pieces = (pieces.round().max(1.0) as u32).min(Destructible::MAX_PIECES);
    }
    if let Some(seed) = seed {
        settings.seed = seed.round().max(0.0) as u32;
    }
    Ok(Some(settings))
}

fn position(payload: &Value) -> Option<Vec3> {
    let values = payload.array("position")?;
    let at = |index: usize| {
        values
            .get(index)
            .and_then(Value::as_f64)
            .map(|value| value as f32)
    };
    Some(Vec3::new(at(0)?, at(1)?, at(2)?))
}

pub(super) fn command(
    document: &mut StudioDocument,
    action: &str,
    payload: &Value,
) -> Result<Value> {
    match action {
        "apply" => {
            let id = target(document, payload)?;
            let settings = settings(document, id, payload)?;
            let pieces = document.fracture(id, settings)?;
            Ok(json!({ "id": id, "pieces": pieces }))
        }
        "remove" => {
            let id = target(document, payload)?;
            document.remove_fracture(id)?;
            document.set_selection([id]);
            Ok(json!({ "id": id }))
        }
        "addPoint" => {
            let id = target(document, payload)?;
            if let Some(within) = payload.uint("within") {
                let owner = target(document, &json!({ "id": within }))?;
                if owner != id {
                    return Err(anyhow!(
                        "Place the guide point on the Object being fractured"
                    ));
                }
            }
            let select = payload.get("select").and_then(Value::as_bool) != Some(false);
            let point = document.add_fracture_point(id, position(payload), select)?;
            Ok(json!({ "id": point }))
        }
        other => Err(anyhow!("no fracture command {other:?}")),
    }
}

impl StudioHost {
    pub(super) fn fracture_in_background(&self, payload: &Value) -> Result<Value, String> {
        let prepared = {
            let project = self.project.borrow();
            let document = project.document();
            let prepare = || -> Result<_> {
                let id = target(document, payload)?;
                document.prepare_fracture(id, settings(document, id, payload)?)
            };
            prepare().map_err(|error| self.refuse(&format!("{error:#}")))?
        };
        let id = prepared.id();
        let spec = self
            .task("fracture.apply", format!("Fracturing {}", prepared.name()))
            .icon("class/cracked-block")
            .claim("geometry")
            .supersede(format!("fracture:{id}"))
            .retry("document.command", &{
                let mut command = payload.as_object().cloned().unwrap_or_default();
                command.insert("command".to_owned(), json!("fracture.apply"));
                command.insert("id".to_owned(), json!(id));
                json!({ "command": command })
            });
        let task = self.run_document_task(
            spec,
            move |_: &StudioHost| {
                Ok(move |ctx: &TaskContext| {
                    ctx.stage("Cutting pieces");
                    ctx.checkpoint()?;
                    let go_on = ctx.reporter();
                    let pieces = prepared.compute(&|share| !go_on(share))?;
                    Ok((prepared, pieces))
                })
            },
            |host: &StudioHost, (prepared, pieces)| {
                host.project
                    .borrow_mut()
                    .document_mut()
                    .apply_fracture(prepared, pieces)
                    .map_err(|error| {
                        host.refuse(&format!("{error:#}"));
                        TaskError::from(error)
                    })?;
                host.announce_document();
                Ok(Commit::done())
            },
        );
        Ok(json!({ "pending": true, "task": task, "id": id }))
    }
}

impl StudioHost {
    pub(super) fn agent_fracture(&self, args: &Value) -> Result<Value> {
        let action = args.text("action").unwrap_or("view");
        let mut command = args.as_object().cloned().unwrap_or_default();
        command.remove("action");
        let run = |name: &str, mut command: serde_json::Map<String, Value>| -> Result<Value> {
            command.insert("command".to_owned(), json!(name));
            self.invoke("document.command", &json!({ "command": command }))
                .map_err(anyhow::Error::msg)
        };
        match action {
            "view" => {
                let project = self.project.borrow();
                let document = project.document();
                let id = target(document, args)?;
                let arena = document.arena();
                let settings = arena
                    .object(id)
                    .and_then(|object| object.destructible().cloned());
                let pieces = crate::document::fracture::pieces_of(document, id);
                let points: Vec<Value> = crate::document::fracture::points_of(document, id)
                    .into_iter()
                    .map(|point| {
                        let at = arena
                            .world_pose(point)
                            .map(|pose| pose.position.to_array())
                            .unwrap_or_default();
                        json!({ "id": point, "position": at })
                    })
                    .collect();
                Ok(json!({
                    "id": id,
                    "fractured": settings.is_some(),
                    "settings": settings.map(|settings| json!({
                        "pattern": crate::document::fracture::pattern_of(settings.pattern).name(),
                        "pieces": settings.pieces,
                        "seed": settings.seed,
                        "strength": settings.strength,
                        "damageRadius": settings.damage_radius,
                        "breakOnImpact": settings.break_on_impact,
                        "collapse": settings.collapse,
                        "debrisLifetime": settings.debris_lifetime,
                        "maxDebris": settings.max_debris,
                        "insideTexture": settings.inside_texture.as_deref(),
                    })),
                    "pieces": pieces,
                    "points": points,
                }))
            }
            "apply" => {
                let wait = args.get("wait").and_then(Value::as_bool).unwrap_or(false);
                command.remove("wait");
                command.insert("background".to_owned(), json!(!wait));
                run("fracture.apply", command)
            }
            "remove" => run("fracture.remove", command),
            "addPoint" => run("fracture.addPoint", command),
            "preview" => run("fracture.preview", command),
            other => Err(anyhow!(
                "no fracture action {other:?}: view, apply, preview, remove or addPoint"
            )),
        }
    }
}

const PREVIEW_RATE: f32 = 60.0;
const PREVIEW_HOLD: f32 = 1.0;

type Frame = Vec<(InstanceId, asterune_game_core::instance::object::Pose)>;

enum Simulated {
    Frame(Frame),
    Failed(String),
}

pub(super) struct Preview {
    started: Option<asterune_platform::time::Instant>,
    sent: Option<usize>,
    frames: Vec<Frame>,
    coming: Option<std::sync::mpsc::Receiver<Simulated>>,
    expected: usize,
    rest: Vec<(InstanceId, asterune_game_core::instance::object::Pose, Vec3)>,
}

impl Preview {
    pub(super) fn start(
        document: &StudioDocument,
        id: InstanceId,
        hit: Option<(Vec3, f32)>,
        seconds: f32,
    ) -> Result<Self> {
        use asterune_game_core::datamodel::RuntimeContext;
        let arena = document.arena();
        if arena
            .object(id)
            .and_then(|object| object.destructible())
            .is_none()
        {
            return Err(anyhow!(
                "Object must be fractured before previewing destruction"
            ));
        }
        let start = arena
            .world_pose(id)
            .ok_or_else(|| anyhow!("target Object is not in World"))?;
        let pieces = crate::document::fracture::pieces_of(document, id);
        let rest = pieces
            .iter()
            .filter_map(|&piece| {
                let object = arena.object(piece)?;
                Some((piece, object.frame, object.size()))
            })
            .collect();
        let expected = (seconds.clamp(0.1, 10.0) * PREVIEW_RATE).round() as usize;
        let scene = arena.share();
        let (send, coming) = std::sync::mpsc::channel();
        asterune_platform::thread::start("fracture-preview", move || {
            let mut world =
                match asterune_game_core::World::from_instance_arena(RuntimeContext::Studio, scene)
                {
                    Ok(world) => world,
                    Err(error) => {
                        let _ = send.send(Simulated::Failed(format!("{error:?}")));
                        return;
                    }
                };
            match hit {
                Some((position, amount)) => {
                    world.damage_destructible(id, position, amount, None, None)
                }
                None => world.shatter_destructible(id),
            };
            let to_object = start.inverse();
            for _ in 0..expected {
                world.step(1.0 / PREVIEW_RATE);
                let frame = pieces
                    .iter()
                    .filter_map(|&piece| Some((piece, to_object.mul(world.world_pose(piece)?))))
                    .collect();
                if send.send(Simulated::Frame(frame)).is_err() {
                    return;
                }
            }
        })
        .map_err(|error| anyhow!("failed to start fracture preview: {error}"))?;
        Ok(Self {
            started: None,
            sent: None,
            frames: Vec::with_capacity(expected),
            coming: Some(coming),
            expected,
            rest,
        })
    }

    pub(super) fn expected(&self) -> usize {
        self.expected
    }

    #[cfg(test)]
    pub(super) fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub(super) fn receive(&mut self) -> Result<(), String> {
        let Some(coming) = &self.coming else {
            return Ok(());
        };
        loop {
            match coming.try_recv() {
                Ok(Simulated::Frame(frame)) => self.frames.push(frame),
                Ok(Simulated::Failed(error)) => {
                    self.coming = None;
                    return Err(error);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(()),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.coming = None;
                    return Ok(());
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn wait(&mut self) -> Result<(), String> {
        if let Some(coming) = self.coming.take() {
            for simulated in coming {
                match simulated {
                    Simulated::Frame(frame) => self.frames.push(frame),
                    Simulated::Failed(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    pub(super) fn at(
        &mut self,
        elapsed: f32,
    ) -> (Vec<asterune_game_core::DocumentTransform>, bool) {
        let size_of = |id: InstanceId| {
            self.rest
                .iter()
                .find(|(piece, ..)| *piece == id)
                .map_or(Vec3::ONE, |rest| rest.2)
        };
        let transform =
            |id: InstanceId, pose: asterune_game_core::instance::object::Pose, size: Vec3| {
                asterune_game_core::DocumentTransform {
                    id,
                    position: pose.position,
                    rotation: pose.rotation,
                    size,
                    component: None,
                }
            };
        let done = self.coming.is_none();
        if done && elapsed >= self.frames.len() as f32 / PREVIEW_RATE + PREVIEW_HOLD {
            return (
                self.rest
                    .iter()
                    .map(|&(id, pose, size)| transform(id, pose, size))
                    .collect(),
                true,
            );
        }
        let index = ((elapsed * PREVIEW_RATE) as usize).min(self.frames.len().saturating_sub(1));
        if self.sent == Some(index) || self.frames.is_empty() {
            return (Vec::new(), false);
        }
        self.sent = Some(index);
        (
            self.frames[index]
                .iter()
                .map(|&(id, pose)| transform(id, pose, size_of(id)))
                .collect(),
            false,
        )
    }
}

impl StudioHost {
    pub(super) fn preview_fracture(&self, payload: &Value) -> Result<Value, String> {
        let preview = {
            let project = self.project.borrow();
            let document = project.document();
            let hit = position(payload).map(|at| (at, payload.float("amount").unwrap_or(f32::MAX)));
            let make = || -> Result<Preview> {
                let id = target(document, payload)?;
                Preview::start(document, id, hit, payload.float("seconds").unwrap_or(2.5))
            };
            make().map_err(|error| self.refuse(&format!("{error:#}")))?
        };
        let frames = preview.expected();
        self.stop_fracture_preview();
        *self.scene.fracture_preview.borrow_mut() = Some(preview);
        Ok(json!(frames))
    }

    fn stop_fracture_preview(&self) {
        if let Some(mut playing) = self.scene.fracture_preview.borrow_mut().take() {
            playing.coming = None;
            let (back, _) = playing.at(f32::MAX);
            self.queue_transforms(back);
        }
    }

    pub(super) fn play_fracture_preview(&self) {
        let Ok(mut held) = self.scene.fracture_preview.try_borrow_mut() else {
            return;
        };
        let Some(preview) = held.as_mut() else {
            return;
        };
        if let Err(error) = preview.receive() {
            drop(held);
            self.stop_fracture_preview();
            self.refuse(&format!("the fracture preview failed: {error}"));
            return;
        }
        let Some(started) = preview
            .started
            .or_else(|| (!preview.frames.is_empty()).then(asterune_platform::time::Instant::now))
        else {
            return;
        };
        preview.started = Some(started);
        let (transforms, over) = preview.at(started.elapsed().as_secs_f32());
        if over {
            *held = None;
        }
        drop(held);
        self.queue_transforms(transforms);
    }

    fn queue_transforms(&self, transforms: Vec<asterune_game_core::DocumentTransform>) {
        let mut queued = self.scene.transforms.borrow_mut();
        for transform in transforms {
            queued.insert(transform.id, transform);
        }
    }
}
