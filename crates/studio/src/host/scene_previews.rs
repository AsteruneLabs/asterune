use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use asterune_game_core::scene::SceneTemplate;
use asterune_studio_services::project::SourceScene;
use serde_json::{Value, json};

use super::StudioHost;

enum Work {
    Draw(Arc<SceneTemplate>),
    Read {
        source: SourceScene,
        project: PathBuf,
    },
}

struct Job {
    key: String,
    id: u64,
    work: Work,
}

struct Done {
    key: String,
    id: u64,
    drawn: Option<(Arc<SceneTemplate>, Value)>,
}

struct Worker {
    jobs: Sender<Job>,
    done: Receiver<Done>,
}

impl Worker {
    fn start() -> Self {
        let (jobs, queue) = std::sync::mpsc::channel::<Job>();
        let (answer, done) = std::sync::mpsc::channel();
        asterune_platform::thread::serve(
            "scene-previews",
            1,
            queue,
            move |Job { key, id, work }| {
                let template = match work {
                    Work::Draw(template) => Some(template),
                    Work::Read { source, project } => {
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            source.template(&project)
                        }))
                        .ok()
                        .and_then(Result::ok)
                    }
                };
                let drawn = template.map(|template| {
                    let shot = shot(&template);
                    (template, shot)
                });
                answer.send(Done { key, id, drawn }).is_ok()
            },
        );
        Self { jobs, done }
    }
}

fn shot(template: &SceneTemplate) -> Value {
    shot_json(&template.key, &crate::scene_preview(template))
}

pub(super) fn shot_json(key: &str, shot: &crate::Preview) -> Value {
    json!({
        "path": key,
        "total": shot.total,
        "limit": crate::PREVIEW_LIMIT,
        "objects": shot
            .parts
            .iter()
            .map(|part| json!({
                "shape": part.shape,
                "size": part.size,
                "position": part.position,
                "rotation": part.rotation,
                "color": part.color,
                "transparency": part.transparency,
                "material": part.material,
                "asset": part.material_asset,
            }))
            .collect::<Vec<_>>(),
    })
}

struct Held {
    template: Option<Arc<SceneTemplate>>,
    shot: Value,
    fresh: bool,
}

#[derive(Default)]
pub(super) struct ScenePreviews {
    held: RefCell<HashMap<String, Held>>,
    pending: RefCell<HashMap<String, u64>>,
    unreadable: RefCell<HashSet<String>>,
    worker: RefCell<Option<Worker>>,
    jobs: Cell<u64>,
}

impl ScenePreviews {
    fn send(&self, job: Job) -> bool {
        let mut worker = self.worker.borrow_mut();
        let worker = worker.get_or_insert_with(Worker::start);
        worker.jobs.send(job).is_ok()
    }

    pub(super) fn changed(&self, key: Option<&str>) {
        let mut held = self.held.borrow_mut();
        match key {
            Some(key) => {
                if let Some(held) = held.get_mut(key) {
                    held.fresh = false;
                }
                self.pending.borrow_mut().remove(key);
                self.unreadable.borrow_mut().remove(key);
            }
            None => {
                for held in held.values_mut() {
                    held.fresh = false;
                }
                self.pending.borrow_mut().clear();
                self.unreadable.borrow_mut().clear();
            }
        }
    }
}

fn pending(mut shot: Value) -> Value {
    shot["pending"] = json!(true);
    shot
}

impl StudioHost {
    pub(super) fn scene_preview(&self, key: &str) -> Result<Value, String> {
        let previews = &self.scene_previews;
        if self.project.borrow().scene_key() == Some(key) {
            let project = self.project.borrow();
            let document = project.document();
            let shot = shot_json(key, &crate::preview_of(document.arena(), document.root()));
            previews.held.borrow_mut().insert(
                key.to_owned(),
                Held {
                    template: None,
                    shot: shot.clone(),
                    fresh: false,
                },
            );
            return Ok(shot);
        }
        let known = self
            .project
            .borrow()
            .files()
            .and_then(|files| files.templates.get(key).cloned());
        let shown = match previews.held.borrow().get(key) {
            Some(held) => {
                let current = match (&known, &held.template) {
                    (None, _) => true,
                    (Some(known), Some(drawn)) => Arc::ptr_eq(known, drawn),
                    (Some(_), None) => false,
                };
                if held.fresh && current {
                    return Ok(held.shot.clone());
                }
                held.shot.clone()
            }
            None => shot_json(key, &crate::Preview::default()),
        };
        if known.is_none() && previews.unreadable.borrow().contains(key) {
            return Ok(shown);
        }
        if previews.pending.borrow().contains_key(key) {
            return Ok(pending(shown));
        }
        let work = match known {
            Some(template) => Work::Draw(template),
            None => Work::Read {
                source: self
                    .project
                    .borrow()
                    .source_scene(key)
                    .map_err(|error| error.to_string())?,
                project: self.project.borrow().root().to_path_buf(),
            },
        };
        let id = previews.jobs.get() + 1;
        previews.jobs.set(id);
        let job = Job {
            key: key.to_owned(),
            id,
            work,
        };
        if !previews.send(job) {
            return Ok(shown);
        }
        previews.pending.borrow_mut().insert(key.to_owned(), id);
        Ok(pending(shown))
    }

    pub(super) fn pump_scene_previews(&self) {
        let previews = &self.scene_previews;
        let done: Vec<Done> = match previews.worker.borrow().as_ref() {
            Some(worker) => worker.done.try_iter().collect(),
            None => return,
        };
        for Done { key, id, drawn } in done {
            {
                let mut pending = previews.pending.borrow_mut();
                if pending.get(&key) != Some(&id) {
                    continue;
                }
                pending.remove(&key);
            }
            match drawn {
                Some((template, shot)) => {
                    let held = Held {
                        template: Some(template),
                        shot,
                        fresh: true,
                    };
                    previews.held.borrow_mut().insert(key.clone(), held);
                }
                None => {
                    previews.unreadable.borrow_mut().insert(key.clone());
                }
            }
            self.push(json!({ "kind": "scenePreview", "key": key }));
        }
    }
}
